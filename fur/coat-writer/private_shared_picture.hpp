// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "garment_studio/gs_pipeline.hpp"
namespace private_shared {
using namespace mgs;
// Explicit shared own-picture diagnostic path only. Validates exact pool bytes/key/mips
// and canonical positive UV sample of every owned source root (no sampler-wrap assumptions).
inline pool::File validated(const std::vector<uint8_t>& bytes,const src::Source& raw,
                            const std::string& expected_sha,uint64_t expected_key,std::ostream& out)
{
 if(sha256_hex(bytes)!=expected_sha||!expected_key)fail("private shared picture SHA/key mismatch");
 auto file=pool::head(bytes);file.bytes=bytes;if(file.keys[file.own]!=expected_key)fail("private shared own picture key mismatch");
 auto levels=pool::read(bytes);if(levels.size()<4)fail("private shared mip readback");
 if(raw.parts.size()!=1)fail("private shared source part identity");const auto&p=raw.parts[0];
 if(p.picture<0||size_t(p.picture)>=raw.large.size()||p.colour!=std::array<uint8_t,3>{255,255,255}||!p.tint.empty())
    fail("private shared source needs one unmodified opaque RGB own picture");
 const auto& source=raw.large[size_t(p.picture)];
 if(source.w!=bc1::SIDE||source.h!=bc1::SIDE||source.px.size()!=size_t(bc1::SIDE)*bc1::SIDE)
    fail("private shared source must decode canonical 2048 color chart");
 if(p.uv.size()!=p.pos.size()||p.idx.size()%6)fail("private shared source root shape");
 std::array<bc1::Picture,4> decoded;
 for(size_t m=0;m<decoded.size();++m)decoded[m]=bc1::decode(levels[m],bc1::SIDE>>m);
 std::array<int,4> worst{};size_t checked=0;
 for(size_t i=0;i<p.idx.size();i+=6){
    const auto a=p.idx[i],b=p.idx[i+1],c=p.idx[i+2];if(a>=p.uv.size()||b>=p.uv.size()||c>=p.uv.size()||a==b||b==c||a==c||
      p.idx[i+3]!=a||p.idx[i+4]!=c||p.idx[i+5]!=b)fail("private shared exact reverse pairs required");
    const V2 va=p.uv[a],vb=p.uv[b],vc=p.uv[c],centroid={(va[0]+vb[0]+vc[0])/3.f,(va[1]+vb[1]+vc[1])/3.f};
    const auto want=source.at(centroid[0],centroid[1]);if(want[3]!=255)fail("private shared root alpha unsupported");
    for(auto u:{va,vb,vc,centroid}){
       for(float x:u)if(!std::isfinite(x)||x<=0.f||x>=.98f)fail("private shared canonical UV outside padded range");
       const auto base=source.at(u[0],u[1]);if(base!=want)fail("private shared source root tile is not uniform");
       // Native slot3 uses int16/8192; test decoded coordinates exactly, including interior.
       for(float& x:u)x=float(std::lround(x*8192.f))/8192.f;
       if(source.at(u[0],u[1])!=want)fail("private shared quantized source chart sample changed");
       for(size_t m=0;m<decoded.size();++m){const uint32_t side=bc1::SIDE>>m;const size_t x=std::min<size_t>(side-1,size_t(u[0]*side)),y=std::min<size_t>(side-1,size_t(u[1]*side));auto got=decoded[m][y*side+x];
          for(size_t k=0;k<3;++k){int delta=std::abs(int(got[k])-int(want[k]));worst[m]=std::max(worst[m],delta);if(m<=2&&delta>8)fail("private shared decoded canonical root RGB mismatch");}}
       ++checked;
    }
 }
 out<<"SHARED_PICTURE_VALIDATED SHA="<<expected_sha<<" key="<<hex64(expected_key)<<" roots="<<p.idx.size()/6<<" samples="<<checked<<" RGB_max_mip0="<<worst[0]<<" mip1="<<worst[1]<<" mip2="<<worst[2]<<" mip3="<<worst[3]<<"\n";
 return file;
}
}

