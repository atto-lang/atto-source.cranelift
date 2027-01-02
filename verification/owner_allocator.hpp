#pragma once
#include <atomic>
#include <cstdint>
#include <limits>
#include <optional>
#include <stdexcept>
namespace atto_reference {
// Zero marks permanent exhaustion. IDs never return to the allocator.
// One allocator per identity domain; do not instantiate one per task.
class OwnerAllocator final {
    std::atomic<std::uint64_t> next_;
public:
    explicit OwnerAllocator(std::uint64_t first=1) noexcept:next_(first){}
    [[nodiscard]] std::optional<std::uint64_t> allocate() noexcept {
        auto old=next_.load(std::memory_order_relaxed);
        while(old!=0){
            const auto next=old==std::numeric_limits<std::uint64_t>::max()?0:old+1;
            if(next_.compare_exchange_weak(old,next,std::memory_order_relaxed,std::memory_order_relaxed))return old;
        }
        return std::nullopt;
    }
};
inline std::uint64_t allocate_task_owner(){
    static OwnerAllocator ids;
    const auto id=ids.allocate();
    if(!id)throw std::overflow_error("task owner identity exhausted");
    return *id;
}
}
