#include <handle_plan.hpp>
#include <cstring>

extern "C" size_t atto_clif_plan(const char *src, size_t size, char *out, size_t limit) noexcept {
    try {
        std::string plan;
        if (!atto_native::handle_plan({src, size}, plan) || plan.size() > limit) return 0;
        std::memcpy(out, plan.data(), plan.size());
        return plan.size();
    } catch (...) {
        return 0;
    }
}

