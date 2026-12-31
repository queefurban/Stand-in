// SPDX-License-Identifier: GPL-3.0-or-later
// Whose coat this is: Jason's or Lucia's. Both can be there; the tables are always those of the one whose coat is in use, and
// change with the played character once nothing of the old coat is left (private_coat_activate.inc). Everything that differs between
// them is here: their skeleton, their model, the suit whose body the coat is drawn on, the piece of clothing the coat's entry is
// modelled on, and the entry's own name (the game's list can hold both at once).
#pragma once
#include <cstdint>
#include "core/coat_bones.hpp"
#include "garment_studio/private_coat_pin.hpp"
#include "garment_studio/private_coat_data.hpp"
#include "garment_studio/private_coat_mailbox.hpp"
#include "garment_studio/private_coat_retirement.hpp"
namespace coat_person {
struct Person {
    uint32_t key;            // joaat32 of player_jason / player_lucia
    uint64_t model;          // as the story plays them
    uint32_t anchor,donor;   // the suit (same one for both), the tank top of men / women
    uint64_t from;           // that top's own model name, murmur3
    int sex;
    const wchar_t* job;
    const char *token,*kit,*base;  // name of the coat's entry, of its model file
    uint32_t item,dictionary;      // joaat of the two
    uint64_t to;                   // murmur3 of the model file's name
};
inline constexpr Person people[2]={
    {0x072b3ff4u,0xfbf1dae41545b75dull,0xfe635241u,0x4336a5cfu,0x27273d60373160daull,1,L"standin-fur-jason","gp51f0a001","modmee_imp_gp51f0a001_m","modmee_imp_gp51f0a001_m_full",0xbd55110cu,0xd8ce73a5u,0xc00a26d1158d84a4ull},
    {0xd058819fu,0x6b13b6b43f959856ull,0xdb6ffe03u,0x28948af1u,0xc30393e5c8e08503ull,2,L"standin-fur-lucia","gp51f0a002","modmee_imp_gp51f0a002_m","modmee_imp_gp51f0a002_m_full",0x570fcb50u,0xc49c4fedu,0x140c90fe24810f77ull}};
inline int who=0;
inline int here=0; // whose coats are in the folder: 1 Jason, 2 Lucia
inline uint32_t key(){return people[who].key;}
// The coat of this character, whether it is the one in use or not. 0: neither of the two.
inline uint32_t item_of(uint32_t k){for(const auto& p:people)if(k && p.key==k)return p.item;return 0;}
inline bool is_coat(uint32_t h){for(const auto& p:people)if(h==p.item)return true;return false;}
// The one to change over to: the played one, if it isn't the one in use and has a coat here. -1: stay.
inline int next(uint32_t played){for(int i=0;i<2;++i)if(i!=who && played && people[i].key==played && here>>i&1)return i;return -1;}
inline const wchar_t* job(){return people[who].job;}
// Lucia is played on a shared model in the story and on her own elsewhere (`own`, 0 until it is known).
inline bool body(uint64_t model,uint64_t own){return model && (model==people[who].model || (who==1 && own && model==own));}
inline void use(bool lucia){
    who=lucia;const auto& p=people[who];
    modmee::coat::useBones(lucia);
    mgs::private_coat::kDonor=p.donor;mgs::private_coat::kAnchor=p.anchor;mgs::private_coat::kSex=p.sex;mgs::private_coat::kAssetFrom=p.from;
    mgs::private_coat::kToken=p.token;mgs::private_coat::kKitName=p.kit;mgs::private_coat::kBaseStem=p.base;mgs::private_coat::kItem=p.item;
    mgs::private_coat::kDictionary=p.dictionary;mgs::private_coat::kAssetTo=p.to;mgs::private_coat_retire::Coat=p.item;
    mgs::private_coat::unload(); // moving parts, fingerprints: read again from this one's own file
    mgs::private_coat_mailbox::kJason=p.model;mgs::private_coat_retire::Jason=p.model;
}
}
