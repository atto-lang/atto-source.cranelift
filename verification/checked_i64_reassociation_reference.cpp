// Host reference only: checked native addition versus an independent wide oracle.
#include <array>
#include <bit>
#include <cstdint>
#include <cstdlib>
#include <iostream>
#include <limits>

struct Outcome {
    int status;
    std::int64_t value;
    bool operator==(const Outcome&) const = default;
};

template<class T> Outcome native(T a, T b, T c, bool right) {
    T prefix{}, total{};
    if (__builtin_add_overflow(right ? b : a, right ? c : b, &prefix)) return {1, 0};
    if (__builtin_add_overflow(prefix, right ? a : c, &total)) return {2, 0};
    return {0, total};
}

template<class T> bool fits(__int128 x) {
    return x >= std::numeric_limits<T>::min() && x <= std::numeric_limits<T>::max();
}

template<class T> Outcome oracle(T a, T b, T c, bool right) {
    const __int128 prefix = right ? __int128(b) + c : __int128(a) + b;
    const __int128 total = __int128(a) + b + c;
    if (!fits<T>(prefix)) return {1, 0};
    if (!fits<T>(total)) return {2, 0};
    return {0, static_cast<std::int64_t>(total)};
}

struct Counts { std::uint64_t cases{}, erase{}, introduce{}, final_only{}, ordinal{}; };
template<class T> void check(T a, T b, T c, Counts& n) {
    const auto l = native(a, b, c, false), r = native(a, b, c, true);
    if (!(l == oracle(a, b, c, false)) || !(r == oracle(a, b, c, true))) std::abort();
    const bool guard = fits<T>(__int128(a) + b) == fits<T>(__int128(b) + c);
    if (guard != (l == r)) std::abort();
    ++n.cases;
    n.erase += l.status != 0 && r.status == 0;
    n.introduce += l.status == 0 && r.status != 0;
    n.final_only += l.status != 0 && fits<T>(__int128(a) + b + c);
    n.ordinal += l.status != 0 && r.status != 0 && l.status != r.status;
}

void report(const char* domain, const Counts& n) {
    if (!n.erase || !n.introduce || !n.final_only || !n.ordinal) std::abort();
    std::cout << "REASSOCIATION_REFERENCE_PASS " << domain << " cases=" << n.cases
              << " erase=" << n.erase << " introduce=" << n.introduce
              << " final_only=" << n.final_only << " ordinal=" << n.ordinal << '\n';
}

int main() {
    Counts small, wide;
    for (int a = -128; a <= 127; ++a)
        for (int b = -128; b <= 127; ++b)
            for (int c = -128; c <= 127; ++c)
                check(static_cast<std::int8_t>(a), static_cast<std::int8_t>(b), static_cast<std::int8_t>(c), small);
    using I = std::int64_t;
    constexpr I lo = std::numeric_limits<I>::min(), hi = std::numeric_limits<I>::max();
    constexpr std::array<I, 15> values{lo, lo+1, lo+2, lo/2, lo/2+1, -2, -1, 0, 1, 2, hi/2, hi/2+1, hi-2, hi-1, hi};
    for (I a : values) for (I b : values) for (I c : values) check(a,b,c,wide);
    std::uint64_t state = 0x5b1d36f1a270e9c3ULL;
    auto next = [&]() { state ^= state << 13; state ^= state >> 7; state ^= state << 17; return std::bit_cast<I>(state); };
    for (int i = 0; i < 100000; ++i) { const I a=next(), b=next(), c=next(); check(a,b,c,wide); }
    if (small.cases != 16777216 || wide.cases != 103375) return 1;
    report("i8", small);
    report("i64", wide);
}
