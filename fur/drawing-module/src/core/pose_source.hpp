#pragma once
#include <cstdint>
// Where the body's data for this frame stands. Old data is no fault: in a pause the body simply isn't posed.
namespace xil::fur_multi{
enum class Source{Live,Held,Wait};
inline Source source_state(int64_t skin_age,uint64_t captured,uint64_t now,bool worked) noexcept {
 if(skin_age>=0&&captured>0&&now+50>=captured&&now<=captured+150)return Source::Live;
 return worked&&captured>0?Source::Held:Source::Wait; // Held: keep the last good pose. Wait: never shown yet, stay folded
}
}
