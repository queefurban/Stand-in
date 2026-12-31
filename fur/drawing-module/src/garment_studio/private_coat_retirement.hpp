// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <atomic>
#include <array>
#include <cstdint>
#include <cstddef>
namespace mgs::private_coat_retire {
constexpr uint64_t StatusMagic=0x32524559414c4953ull; // SILAYER2
constexpr uint64_t RequestMagic=0x32565145524c4953ull; // SILREQV2
constexpr uint64_t Version=2, MaxAge=250;inline uint64_t Jason=0xfbf1dae41545b75dull;
inline uint32_t Coat=0xbd55110cu;constexpr uint32_t Variant=0x44e21c90u;
constexpr size_t StatusWords=128, RequestWords=32, Row0=32, Stride=24, MaxRows=4;
constexpr std::array<uint64_t,4> Receipt{0x956d63d1d2d9b800ull,0x2b7a47302907102cull,0x3df8998ff2596028ull,0x272efd5487554e56ull};
enum State:uint64_t {Offline=0,Available=1,Observe=2,Retiring=3,Retired=4,Denied=5,Acknowledged=6};
enum Op:uint64_t {ObserveRequest=1,AckStopped=2,WriteRequest=3};
enum Why:uint64_t {None=0,BadRequest=1,NoWriteLease=2,Stale=3,OwnerChanged=4,Released=5,Expired=6,StackUnproven=7};
template<size_t N> struct alignas(8) Wire { std::atomic<uint64_t> word[N]{}; };
using Status=std::array<uint64_t,StatusWords>;using Request=std::array<uint64_t,RequestWords>;
using StatusWire=Wire<StatusWords>;using RequestWire=Wire<RequestWords>;
static_assert(sizeof(StatusWire)==1024 && sizeof(RequestWire)==256 && std::atomic<uint64_t>::is_always_lock_free);
template<size_t N> bool commit(Wire<N>& w,const std::array<uint64_t,N>& v){
 uint64_t seq=w.word[0].load();
 if((seq&1)||seq>UINT64_MAX-2||!w.word[0].compare_exchange_strong(seq,seq+1))return false;
 for(size_t i=1;i<N;++i)w.word[i].store(v[i]);w.word[0].store(seq+2);return true;
}
template<size_t N> bool read(const Wire<N>& w,std::array<uint64_t,N>& v){
 uint64_t seq=w.word[0].load();if(!seq||(seq&1))return false;
 for(size_t i=1;i<N;++i)v[i]=w.word[i].load();
 if(w.word[0].load()!=seq)return false;v[0]=seq;return true;
}
inline uint64_t pack(uint32_t lo,uint32_t hi){return uint64_t(lo)|(uint64_t(hi)<<32);}
inline Status blank(uint64_t life){Status s{};s[1]=StatusMagic;s[2]=Version;s[3]=sizeof(StatusWire);s[4]=life;for(size_t i=0;i<4;++i)s[12+i]=Receipt[i];return s;}
inline size_t row(size_t i){return Row0+i*Stride;}
inline bool verified_stack(const Status& s){
 if(s[1]!=StatusMagic||s[2]!=Version||s[3]!=sizeof(StatusWire)||!s[4]||!s[6]||!s[8]||(s[8]&1)||s[11]||!s[16]||!s[18]||!s[19]||s[20]!=Jason||
    !s[21]||s[21]>MaxRows||s[22]>=s[21])return false;
 for(size_t i=0;i<4;++i)if(s[12+i]!=Receipt[i])return false;
 for(size_t i=26;i<Row0;++i)if(s[i])return false;
 for(size_t i=s[21];i<MaxRows;++i)for(size_t j=0;j<Stride;++j)if(s[row(i)+j])return false;
 unsigned pins=0;
 for(size_t i=0;i<s[21];++i){
  size_t r=row(i);for(size_t j=10;j<Stride;++j)if(s[r+j])return false;const bool imported=s[r+9]==2;
  if(imported){if(i!=s[22]||s[r]!=pack(Coat,Variant))return false;++pins;}
  else if(s[r+9]!=1||uint32_t(s[r])==Coat)return false;
  if(!uint32_t(s[r])||!uint32_t(s[r+1])||!s[r+2]||!s[r+4]||!s[r+5]||s[r+6]!=Jason||
     !uint32_t(s[r+7])||!uint32_t(s[r+7]>>32)||uint32_t(s[r+7]>>32)!=uint32_t(s[row(0)+7]>>32)||s[r+8]!=s[7]||
     (s[r+2]==s[16]&&s[r+3]==s[17])||s[r+4]==s[18]||s[r+5]==s[19])return false;
  for(size_t j=0;j<i;++j){size_t p=row(j);if((s[r+2]==s[p+2]&&s[r+3]==s[p+3])||s[r+4]==s[p+4]||s[r+5]==s[p+5]||uint32_t(s[r])==uint32_t(s[p]))return false;}
 }
 return pins==1;
}
inline bool same_stack(const Status&a,const Status&b){
 if(!verified_stack(a)||!verified_stack(b)||a[4]!=b[4]||a[7]!=b[7]||a[21]!=b[21]||a[22]!=b[22])return false;
 for(size_t i=16;i<=20;++i)if(a[i]!=b[i])return false;
 for(size_t i=0;i<a[21];++i){size_t r=row(i);for(size_t j=0;j<10;++j){
  if(j==7){if(uint32_t(a[r+j]>>32)!=uint32_t(b[r+j]>>32))return false;}
  else if(a[r+j]!=b[r+j])return false;
 }}
 return true;
}
inline bool bound(const Request&r,const Status&s,bool exact_seq){
 if(!r[0]||(r[0]&1)||r[1]!=RequestMagic||r[2]!=Version||r[3]!=sizeof(RequestWire)||
    !r[4]||r[4]!=s[4]||!r[6]||r[8]!=s[7]||r[9]!=s[16]||r[10]!=s[17]||
    s[22]>=MaxRows||!s[21]||s[22]>=s[21]||r[13]!=pack(Coat,Variant)||r[22])return false;
 if(exact_seq && r[7]!=s[8])return false;
 const auto p=row(s[22]);
 if(r[11]!=s[p+2]||r[12]!=s[p+3]||r[14]!=s[p+1])return false;
 for(size_t i=0;i<4;++i)if(r[16+i]!=Receipt[i])return false;
 for(size_t i=23;i<RequestWords;++i)if(r[i])return false;
 return true;
}
// Pure owner-thread control logic. No active write permission exists. Retirement
// is never delayed by an observer or a request.
struct Protocol{
 Status status{}; uint64_t seen=0,token=0,expiry=0,retired_token=0,nonce=0,ack=0;
 void begin(uint64_t life){status=blank(life);seen=token=expiry=retired_token=nonce=ack=0;}
 void revoke(State state,Why why,uint64_t now){
  if(token)retired_token=token;token=0;expiry=0;
  status[5]=state;status[6]=now;status[9]=seen;status[10]=retired_token;status[11]=0;status[23]=why;status[24]=0;status[25]=ack;
 }
 void retire(uint64_t now){revoke(Retiring,OwnerChanged,now);}
 void retired(uint64_t now){revoke(Retired,Released,now);}
 void offline(uint64_t now){revoke(Offline,Released,now);status[4]=0;}
 void unavailable(uint64_t now){if(status[5]!=Retiring&&status[5]!=Retired&&status[5]!=Acknowledged)revoke(Denied,StackUnproven,now);}
 void request(const Request&r,uint64_t now){
  if(!r[0]||(r[0]&1)||r[0]==seen)return;
  // Reject replays after an accepted newer sequence.
  if(r[0]<seen){revoke(Denied,Stale,now);return;}
  seen=r[0];status[9]=seen;
  if(r[5]==WriteRequest){revoke(Denied,NoWriteLease,now);return;}
  if(!bound(r,status,true)){revoke(Denied,BadRequest,now);return;}
  if(r[5]==ObserveRequest && (status[5]==Available||status[5]==Observe) && verified_stack(status)&&
     r[15]==0 && r[20]>0 && r[20]<=MaxAge && r[21]==0 && now>=status[6] && now-status[6]<=MaxAge &&
     now<=UINT64_MAX-r[20] && r[6]!=nonce){
     nonce=r[6];token=(status[4]^r[6]^seen^status[8]);if(!token)token=1;
     expiry=now+r[20];status[5]=Observe;status[10]=token;status[11]=0;status[23]=None;status[24]=expiry;return;
  }
  if(r[5]==AckStopped && retired_token && r[15]==retired_token && !r[20]&&!r[21]&&
       (status[5]==Retiring||status[5]==Retired||status[5]==Denied)){ack=retired_token;status[5]=Acknowledged;status[25]=ack;status[10]=retired_token;return;}
  revoke(Denied,BadRequest,now);
 }
 void update(const Status& current, const Request* req,uint64_t now){
  if(!verified_stack(current)){unavailable(now);if(req)request(*req,now);return;}
  const bool same=same_stack(status,current);
  // Request was made against the immediately prior published snapshot, not
  // the next unsent sequence. Accept only unchanged full identities, and only
  // for an observation request while that prior snapshot was itself fresh.
  const bool prior_bound=req && req->at(5)==ObserveRequest && same &&
      (status[5]==Available||status[5]==Observe) && status[6] &&
      now>=status[6] && now-status[6]<=MaxAge && bound(*req,status,true);
  const bool maintain=same&&token&&now<=expiry&&status[5]==Observe;
  if(token&&!maintain){retired_token=token;token=0;expiry=0;}
  status=current;status[5]=maintain?Observe:Available;status[9]=seen;status[10]=token;status[11]=0;status[23]=None;status[24]=expiry;status[25]=ack;
  if(req){
    if(prior_bound){Request verified=*req;verified[7]=status[8];request(verified,now);}
    else request(*req,now);
  }
 }
};
}
