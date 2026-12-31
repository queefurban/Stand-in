// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <atomic>
#include <array>
#include <cstdint>
#include <cstddef>
namespace mgs::private_coat_mailbox {
inline constexpr uint64_t kMagic=0x313054414f434953ull;
inline constexpr uint64_t kVersion=1, kBytes=256, kValid=31, kMaxAgeMs=250;
inline uint64_t kJason=0xfbf1dae41545b75dull;
inline constexpr size_t kWords=32;
using Snapshot=std::array<uint64_t,kWords>;
struct alignas(8) Mailbox {std::atomic<uint64_t> word[kWords]{};};
static_assert(sizeof(Mailbox)==kBytes && alignof(Mailbox)>=8);
static_assert(std::atomic<uint64_t>::is_always_lock_free);
inline uint64_t pack(uint32_t lo,uint32_t hi){return uint64_t(lo)|(uint64_t(hi)<<32);}
inline bool commit(Mailbox& box,const Snapshot& value){
    uint64_t seq=box.word[0].load();
    if((seq&1) || seq>UINT64_MAX-2 || !box.word[0].compare_exchange_strong(seq,seq+1))return false;
    for(size_t i=1;i<kWords;++i)box.word[i].store(value[i]);
    box.word[0].store(seq+2);
    return true;
}
inline bool read_stable(const Mailbox& box,Snapshot& value){
    const uint64_t before=box.word[0].load();
    if(!before || (before&1))return false;
    for(size_t i=1;i<kWords;++i)value[i]=box.word[i].load();
    const uint64_t after=box.word[0].load();
    if(before!=after || (after&1))return false;
    value[0]=after;return true;
}
inline Snapshot empty(uint64_t life){
    Snapshot x{};x[1]=kMagic;x[2]=kVersion;x[3]=kBytes;x[4]=life;return x;
}
inline bool well_formed(const Snapshot& x, uint64_t life, uint64_t now,
    uint32_t item, uint32_t donor, uint64_t picture, const std::array<uint64_t,4>& receipt){
    if(!x[0]||(x[0]&1)||x[1]!=kMagic||x[2]!=kVersion||x[3]!=kBytes||
       !life||x[4]!=life||x[5]!=kValid||!x[6]||now<x[6]||now-x[6]>kMaxAgeMs||
       x[7]!=x[8]||uint32_t(x[9])!=item||x[10]!=donor||x[11]!=picture)return false;
    for(size_t i=0;i<4;++i)if(x[12+i]!=receipt[i])return false;
    if(!x[16]||!x[18]||(x[16]==x[18]&&x[17]==x[19])||!x[20]||!x[21]||x[20]==x[21]||
       !x[22]||!x[23]||x[22]==x[23]||x[28]!=kJason||x[29]!=kJason||
       !uint32_t(x[30])||uint32_t(x[30])==item||!uint32_t(x[31])||!uint32_t(x[31]>>32))return false;
    if(x[27]!=7ull)return false;
    for(size_t i=24;i<=26;++i){
        if(!uint32_t(x[i]>>32) || (uint32_t(x[i])&0x0fffffffu)==0x0fffffffu)return false;
        for(size_t j=24;j<i;++j)if(uint32_t(x[i])==uint32_t(x[j]))return false;
    }
    return true; // structural producer proof only, NOT renderer alias certification
}
}
