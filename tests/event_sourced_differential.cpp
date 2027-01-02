// Runs the same event-sourced actor from two compilers on the same random values, and
// fails if any result differs. Each input line is: name, two shared libraries, and the
// constants of its source as text in hex. tests/event_sourced_actor_v1.test.mjs runs it.
#include "EventSourcedActorV1.hpp"

#include <dlfcn.h>
#include <iostream>
#include <limits>
#include <random>
#include <sstream>

using namespace atto::event_sourced_v1;

static std::mt19937_64 dice;
static std::size_t pick(std::size_t n) { return static_cast<std::size_t>(dice() % n); }

/// The cases of a stored type, as the kinds of their fields: i, b or s.
static std::vector<std::string> cases_of(const std::string& text) {
    if (text == "int" || text == "bool" || text == "string") return {text.substr(0, 1)};
    std::vector<std::string> out;
    std::istringstream lines(text.substr(text.find('\n') + 1));
    for (std::string line; std::getline(lines, line);) {
        std::string kinds;
        for (auto at = line.find(':'); at != line.npos; at = line.find(':', at + 1)) kinds += line.at(at + 1);
        out.push_back(kinds);
    }
    return out;
}

struct Side {
    const Program* program;
    std::vector<Cell> out;
    std::int64_t count;
    std::int32_t code;
};

struct Pair {
    Side sides[2];
    std::vector<std::string> texts;
    std::vector<std::int64_t> numbers;
    std::int64_t results[4] = {0, 0, 0, 0};

    /// The cells point into `texts` or into constants of a program.
    std::vector<Cell> any(const Type& type) {
        const auto cases = cases_of(type.text());
        // Now and then a case that the program does not know.
        const std::size_t which = type.is_enum() && pick(20) == 0 ? cases.size() : pick(cases.size());
        std::vector<Cell> cells(type.width());
        cells[0].number = static_cast<std::int64_t>(which) + 1;
        if (which == cases.size()) return cells;
        for (std::size_t i = 0; i < cases[which].size(); ++i) {
            Cell& cell = cells[i + 1];
            if (cases[which][i] == 'i') cell.number = numbers[pick(numbers.size())];
            else if (cases[which][i] == 'b') cell.number = pick(2) != 0;
            else {
                const auto& text = texts[pick(texts.size())];
                cell = {static_cast<std::int64_t>(text.size()), text.data()};
            }
        }
        return cells;
    }

    /// Calls both sides and compares. `type` is what code 0 returns.
    template <class Call> void both(const Type& type, bool list, Call call) {
        std::string found[2];
        for (int i = 0; i < 2; ++i) {
            Side& side = sides[i];
            side.out.assign(type.width() * (MAX_EVENTS + 1), Cell{});
            side.count = -1;
            side.code = call(*side.program, side.out.data(), &side.count);
            std::ostringstream text;
            text << side.code << ' ' << side.count;
            const auto add = [&](const Type& one, const Cell* cells) {
                text << " |";
                for (const auto byte : one.encode(cells)) text << ' ' << int(byte);
            };
            if (side.code == 3) add(Type("string"), side.out.data());
            if (side.code == 0)
                for (std::int64_t n = 0; n < (list ? side.count : 1); ++n) add(type, side.out.data() + n * std::int64_t(type.width()));
            found[i] = text.str();
        }
        if (found[0] != found[1]) throw std::runtime_error("'" + found[0] + "' and '" + found[1] + "'");
        ++results[sides[0].code];
    }

    void run(int steps) {
        const Program &p = *sides[0].program, &q = *sides[1].program;
        for (const auto field : {&Program::space, &Program::actor_type, &Program::state_type, &Program::command_type, &Program::event_type, &Program::effect_type})
            if (!(p.*field) != !(q.*field) || (p.*field && std::strcmp(p.*field, q.*field) != 0)) throw std::runtime_error("the types differ");
        if (p.version != q.version || !p.effects != !q.effects) throw std::runtime_error("the programs differ");
        // Each compiler trusts only the states that it saved itself.
        if (std::memcmp(p.replay_rules, q.replay_rules, 32) == 0) throw std::runtime_error("the replay rules are equal");
        const Type state(p.state_type), command(p.command_type), event(p.event_type);
        both(state, false, [](const Program& one, Cell* out, std::int64_t*) { return one.initial(out); });
        for (int step = 0; step < steps; ++step) {
            const auto before = any(state), asked = any(command), happened = any(event);
            both(event, true, [&](const Program& one, Cell* out, std::int64_t* count) { return one.decide(before.data(), asked.data(), out, count); });
            // A case that the state does not know cannot be stored, so there is none here.
            if (static_cast<std::size_t>(before[0].number) <= cases_of(state.text()).size())
                both(state, false, [&](const Program& one, Cell* out, std::int64_t*) { return one.apply_event(before.data(), happened.data(), out); });
            if (p.effects)
                both(Type(p.effect_type), true, [&](const Program& one, Cell* out, std::int64_t* count) { return one.effects(before.data(), happened.data(), out, count); });
        }
    }
};

int main(int argc, char** argv) {
    dice.seed(argc > 1 ? std::stoull(argv[1]) : 1);
    const int steps = argc > 2 ? std::stoi(argv[2]) : 2000;
    int wrong = 0;
    for (std::string line; std::getline(std::cin, line);) {
        std::istringstream words(line);
        std::string name, file;
        words >> name;
        Pair pair;
        using Limits = std::numeric_limits<std::int64_t>;
        pair.numbers = {0, 1, -1, 2, 10, Limits::min(), Limits::max(), Limits::min() + 1, Limits::max() - 1, Limits::max() / 2 + 1, 3037000500, static_cast<std::int64_t>(dice())};
        pair.texts = {"", "a", "b", "ab", std::string("a\0b", 3), "zo\xc3\xab"};
        for (Side& side : pair.sides) {
            words >> file;
            void* library = dlopen(file.c_str(), RTLD_NOW | RTLD_LOCAL);
            side.program = library ? static_cast<const Program*>(dlsym(library, "atto_event_sourced_program_v1")) : nullptr;
            if (!side.program) { std::cerr << name << ": " << dlerror() << '\n'; return 2; }
        }
        for (std::string hex; words >> hex;) {
            std::string text;
            for (std::size_t i = 0; i < hex.size(); i += 2) text += static_cast<char>(std::stoi(hex.substr(i, 2), nullptr, 16));
            if (text.size() < 19 && text.find_first_not_of("0123456789") == text.npos)
                for (const int near : {-1, 0, 1}) pair.numbers.push_back(std::stoll(text) + near);
            pair.texts.push_back(text);
        }
        try {
            pair.run(steps);
            std::cout << name;
            for (const auto count : pair.results) std::cout << ' ' << count;
            std::cout << '\n';
        } catch (const std::exception& error) {
            ++wrong;
            std::cout << name << " differs: " << error.what() << '\n';
        }
    }
    return wrong != 0;
}
