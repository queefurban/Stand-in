// Written by public-coat/module/make.py. The name is fixed, the fingerprints come from the coat's data file.
// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <cstdint>
#include <array>
#include <string>
namespace mgs::private_coat {
inline constexpr bool kRuntimeApproved=true; // PRIVATE stock Layer diagnostic eligibility only; no automatic activation or Stand-In admission
inline const char* kToken="gp51f0a001";
inline const char* kKitName="modmee_imp_gp51f0a001_m";
inline const char* kBaseStem="modmee_imp_gp51f0a001_m_full";
inline uint32_t kItem=0xbd55110cu;
inline uint32_t kDonor=0x4336a5cfu,kAnchor=0xfe635241u;inline int kSex=1; // of the character the coat is for: coat_person.hpp
inline uint32_t kDictionary=0xd8ce73a5u;
inline uint64_t kPicture=0; // 0 until the data file was read
inline uint64_t kAssetFrom=0x27273d60373160daull,kAssetTo=0xc00a26d1158d84a4ull;
struct FilePin {std::string name; uint64_t bytes=0; std::string sha; int64_t rekey_offset=-1;};
inline std::array<FilePin,7> kFiles{};
}
