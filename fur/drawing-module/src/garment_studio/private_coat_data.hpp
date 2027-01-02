// SPDX-License-Identifier: GPL-3.0-or-later
// The coat's own data file, `coat.sif` beside its folder: fingerprints of its files and what moves it.
// Text, one entry a line. Read once a session, all of it or nothing. It can only fill the fixed-size
// tables below; names, bones and numbers are checked against what this module knows.
#pragma once
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <sstream>
#include <string>
#include "private_coat_pin.hpp"
#include "core/coat_bones.hpp"
namespace mgs::private_coat {
inline const char* loadWhy="";
struct CoatData {
    uint64_t picture=0;std::array<FilePin,7> files{};
    int extraCount=0,shiftCount=0,tipCount=0;modmee::coat::Tip tip[modmee::coat::tips]{};
    modmee::coat::Extra extra[modmee::coat::extras]{};modmee::coat::Shift shift[modmee::coat::shifts]{};
};
inline int boneAt(long index){for(int i=0;i<modmee::coat::bones;++i)if(modmee::coat::bone[i].index==index)return i;return -1;}
// A bone may carry one thing only, must be no body bone and nothing a body bone hangs on.
inline bool freeLeaf(int b,const CoatData& d){
    using namespace modmee::coat;
    if(b<0)return false;
    for(const auto& r:role)if(r.bone==b||r.other==b)return false;
    for(const auto& r:role)for(int i:{r.bone,r.other})for(int n=0;i>=0&&n<bones;++n,i=bone[i].parent)if(i==b)return false;
    for(int i=0;i<d.extraCount;++i)if(d.extra[i].bone==b)return false;
    for(int i=0;i<d.shiftCount;++i)if(d.shift[i].bone==b)return false;
    for(int i=0;i<d.tipCount;++i)if(d.tip[i].bone==b)return false;
    return true;
}
inline bool parse(std::istream& in,CoatData& d,const char*& why){
    using namespace modmee::coat;
    d=CoatData{};std::string line;bool head=false,end=false;size_t files=0;
    const std::string base=kBaseStem;
    const std::array<std::string,7> names={"additem.txt","manifest.txt","picture.ttpf","picture.txt",base+"+hi.zdd",base+".zdd",base+"+lo.zdd"};
    auto no=[&](const char* w){why=w;return false;};
    auto hex=[](const std::string& s,size_t n){return s.size()==n&&s.find_first_not_of("0123456789abcdef")==std::string::npos;};
    while(std::getline(in,line)){
        if(!line.empty()&&line.back()=='\r')line.pop_back();
        if(line.empty()||line[0]=='#')continue;
        if(end)return no("something after its end");
        std::istringstream s(line);std::string key,rest;s>>key;
        if(!head){int v=0;if(key!="standin-coat"||!(s>>v)||v!=1||(s>>rest))return no("not a coat file of this version");head=true;continue;}
        if(key=="end"){if(s>>rest)return no("end");end=true;}
        else if(key=="picture"){std::string h;if(d.picture||!(s>>h)||!hex(h,16)||(s>>rest))return no("picture");d.picture=std::strtoull(h.c_str(),nullptr,16);if(!d.picture)return no("picture");}
        else if(key=="file"){
            if(files>=names.size())return no("too many files");
            auto& f=d.files[files];if(!(s>>f.name>>f.bytes>>f.sha>>f.rekey_offset)||(s>>rest))return no("file line");
            const bool model=files>=4;
            if(f.name!=names[files]||!hex(f.sha,64)||!f.bytes||f.bytes>(64ull<<20)||(model?(f.rekey_offset<16||uint64_t(f.rekey_offset)+4>f.bytes):f.rekey_offset!=-1))return no("file line");
            ++files;
        }else if(key=="extra"){
            if(d.shiftCount||d.tipCount||d.extraCount>=extras)return no("too many moving parts");
            long joint=-1,index=-1;int anchor=-1;if(!(s>>joint>>index>>anchor))return no("moving part");
            Extra x{int(joint),0,anchor,{},false};
            if(s>>rest)for(int k=0;k<3;++k){if(k&&!(s>>rest))return no("moving part");char* e=nullptr;x.at[k]=std::strtof(rest.c_str(),&e);uint32_t u;std::memcpy(&u,&x.at[k],4);if(*e||(u&0x7f800000u)==0x7f800000u||x.at[k]>4.f||x.at[k]<-4.f)return no("moving part");x.even=true;}
            if(s>>rest)return no("moving part");
            const int b=boneAt(index);
            if(joint<0||joint>65535||anchor<0||anchor>=roles||!freeLeaf(b,d))return no("moving part");
            for(int i=0;i<d.extraCount;++i)if(d.extra[i].joint==joint)return no("moving part twice");
            x.bone=b;d.extra[d.extraCount++]=x;
        }else if(key=="shift"){
            if(d.shiftCount>=shifts)return no("too many shifts");
            long index=-1;int anchor=-1,on=-1;if(!(s>>index>>anchor>>on)||on<0||on>1)return no("shift");
            Shift x{boneAt(index),anchor,on==1,{}};
            if(anchor<0||anchor>=(on?d.extraCount:roles)||!freeLeaf(x.bone,d))return no("shift");
            for(auto& p:x.at)for(float& v:p){std::string t;if(!(s>>t))return no("shift");char* e=nullptr;v=std::strtof(t.c_str(),&e);uint32_t u;std::memcpy(&u,&v,4);if(*e||(u&0x7f800000u)==0x7f800000u||v>.25f||v<-.25f)return no("shift");}
            if(s>>rest)return no("shift");
            d.shift[d.shiftCount++]=x;
        }else if(key=="tip"){ // hair tips that move
            if(d.tipCount>=tips)return no("too many tips");
            long index=-1;int anchor=-1,on=-1;if(!(s>>index>>anchor>>on)||on<0||on>1)return no("tip");
            Tip x{boneAt(index),anchor,on==1,{},{},{},0,0,0};
            if(anchor<0||anchor>=(on?d.extraCount:roles)||!freeLeaf(x.bone,d))return no("tip");
            float v[13];for(float& q:v){std::string t;if(!(s>>t))return no("tip");char* e=nullptr;q=std::strtof(t.c_str(),&e);uint32_t u;std::memcpy(&u,&q,4);if(*e||(u&0x7f800000u)==0x7f800000u)return no("tip");}
            x.beat=-1.f;if(s>>rest){char* e=nullptr;x.beat=std::strtof(rest.c_str(),&e);if(*e||!(x.beat>=0.f&&x.beat<1.f)||(s>>rest))return no("tip");}
            for(int k=0;k<3;++k){x.mid[k]=v[k];x.lay[k]=v[3+k];x.wet[k]=v[6+k];if(v[k]>4.f||v[k]<-4.f||v[6+k]>.03f||v[6+k]<-.03f)return no("tip");}
            const float l=x.lay[0]*x.lay[0]+x.lay[1]*x.lay[1]+x.lay[2]*x.lay[2];if(l<.98f||l>1.02f)return no("tip");
            for(int k=9;k<12;++k)if(v[k]<0||v[k]>.03f)return no("tip");
            x.fwd=v[9];x.back=v[10];x.side=v[11];x.hz=v[12];if(!(x.hz>=1.f&&x.hz<=8.f))return no("tip");d.tip[d.tipCount++]=x;
        }else return no("unknown line");
    }
    if(!head||!end)return no("incomplete");
    if(files!=names.size()||!d.picture)return no("incomplete");
    return true;
}
// Before the coat is made, on the game's script thread. The pose jobs read the tables only while a coat exists.
// Read once for each coat (by its name) and kept: a change of character only fills the tables again.
struct Loaded {std::string name;bool good=false;const char* why="";CoatData d;};
inline std::array<Loaded,2> loadedFiles{};
inline const Loaded* inUse=nullptr;
inline void unload() noexcept {inUse=nullptr;kPicture=0;for(auto& f:kFiles)f={};}
inline bool load(const std::filesystem::path& p) noexcept {
    if(inUse)return inUse->good;
    try{
        Loaded* x=nullptr;for(auto& l:loadedFiles)if(l.name==kBaseStem||(!x&&l.name.empty()))x=&l;
        if(!x){loadWhy="no room";return false;}
        if(x->name.empty()){
            x->name=kBaseStem;
            [&]{
                std::error_code ec;const auto size=std::filesystem::file_size(p,ec);
                if(ec||std::filesystem::is_symlink(p,ec)){x->why="not found";return;}
                if(size>(1u<<20)){x->why="too large";return;}
                std::ifstream in(p,std::ios::binary);
                if(!in){x->why="not readable";return;}
                x->good=parse(in,x->d,x->why);
            }();
        }
        loadWhy=x->why;
        if(!x->good){inUse=x;return false;}
        const auto& d=x->d;kFiles=d.files;
        // Once for each character: a parked coat of this one may be reading them right now.
        auto& t=modmee::coat::tables[modmee::coat::mainTables];static std::array<bool,2> filled{};
        if(!filled[modmee::coat::mainTables]){
            std::memcpy(t.extra,d.extra,sizeof d.extra);std::memcpy(t.shift,d.shift,sizeof d.shift);std::memcpy(t.tip,d.tip,sizeof d.tip);t.tipCount=d.tipCount;t.extraCount=d.extraCount;t.shiftCount=d.shiftCount;filled[modmee::coat::mainTables]=true;
        }
        kPicture=d.picture;
        inUse=x;return true;
    }catch(...){loadWhy="not readable";return false;}
}
}
