// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "private_coat_pin.hpp"
#include "private_coat_data.hpp"
#include "garment_studio/gs_util.hpp"
namespace mgs::private_coat {
inline uint32_t get32(const std::vector<uint8_t>& bytes, size_t at) {
    return uint32_t(bytes[at]) | (uint32_t(bytes[at+1])<<8) |
        (uint32_t(bytes[at+2])<<16) | (uint32_t(bytes[at+3])<<24);
}
inline void put32(std::vector<uint8_t>& bytes, size_t at, uint32_t value) {
    for (unsigned i=0;i<4;++i) bytes[at+i]=uint8_t(value>>(8*i));
}
inline bool verify_file(const fs::path& p,const FilePin& f) noexcept {
    try {
        const auto bytes=read_file(p,f.bytes,"pinned private kit entry");
        return bytes.size()==f.bytes && sha256_hex(bytes)==f.sha &&
            (f.rekey_offset<0 || (size_t(f.rekey_offset)+4<=bytes.size() &&
            get32(bytes,size_t(f.rekey_offset))==kDictionary));
    } catch (...) { return false; }
}
inline bool verify_source(const fs::path& dir) noexcept {
    try {
        if (is_link(dir) || !fs::is_directory(dir)) return false;
        std::set<std::string> seen;
        for (const auto& entry:fs::directory_iterator(dir)) {
            if (!entry.is_regular_file() || is_link(entry.path())) return false;
            seen.insert(entry.path().filename().string());
        }
        if (seen.size()!=kFiles.size()) return false;
        for (const auto& f:kFiles)
            if (!seen.contains(f.name) || !verify_file(dir/f.name,f)) return false;
        return true;
    } catch (...) { return false; }
}
inline bool verify_rekey_bytes(std::vector<uint8_t> bytes, const FilePin& pin,uint32_t host) noexcept {
    if (!host || host==kDictionary || pin.rekey_offset<0 || bytes.size()!=pin.bytes ||
        size_t(pin.rekey_offset)+4>bytes.size() || get32(bytes,size_t(pin.rekey_offset))!=host) return false;
    put32(bytes,size_t(pin.rekey_offset),kDictionary);
    try {return sha256_hex(bytes)==pin.sha;} catch (...) {return false;}
}
inline bool verify_copied_host(const fs::path& live, const std::string& host,uint32_t host_hash) noexcept {
    try {
        if (host.empty() || host.find_first_not_of("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_")!=std::string::npos ||
            is_link(live) || !fs::is_directory(live)) return false;
        for (size_t i=4;i<kFiles.size();++i) {
            const auto suffix = std::string(kFiles[i].name).substr(std::strlen(kBaseStem));
            const auto& pin=kFiles[i];
            if (!verify_rekey_bytes(read_file(live/(host+suffix),pin.bytes,"pinned private host entry"),pin,host_hash)) return false;
        }
        return true;
    } catch (...) {return false;}
}
// Values populated solely by the existing provider's actual Added record, worker
// and readback. They are never caller-defined flags or a loose hash allowlist.
struct RegistrationFacts {
    uint32_t item=0,donor=0,selected_variant=0,actual_variant=0;
    uint64_t picture=0,registration_gen=0,current_gen=0;
    unsigned sex=0,states=0,patched=0,files=0,held=0,host_pairs=0;
    int mode=-1;
    bool known_kit_name=false, in_catalog=false, worker_source=false, worker_copy=false,
        same_chosen_host=false, actual_slots_match=false, distinct_slots=false,
        real_category_and_place=false, scratch_single_exact=false, real_player_jason=false,
        native_anchor_verified=false, layered_selected=false, distinct_store=false,
        exact_child_identity=false;
};
inline bool registration_qualifies(const RegistrationFacts& f) {
    return f.item==kItem && f.donor==kDonor && f.selected_variant==f.actual_variant &&
        f.picture==kPicture && f.sex==unsigned(kSex) && f.known_kit_name && f.mode==0 &&
        f.in_catalog && f.states>0 && f.patched==f.states && f.files==3 && f.held==3 && f.host_pairs==1 &&
        f.worker_source && f.worker_copy && f.same_chosen_host && f.actual_slots_match && f.distinct_slots &&
        f.real_category_and_place && f.scratch_single_exact && f.registration_gen==f.current_gen;
}
inline bool may_plan_for_qa(const RegistrationFacts& f) {
    return registration_qualifies(f) && f.real_player_jason && f.native_anchor_verified && f.layered_selected;
}
inline bool may_show(const RegistrationFacts& f) {
    return kRuntimeApproved && may_plan_for_qa(f) && f.distinct_store && f.exact_child_identity;
}
}
