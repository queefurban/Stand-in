// SPDX-License-Identifier: GPL-3.0-or-later
// Optional coordination/status only; never freezes, delays or authorizes a write.
// Existing private v29 owner/lifetime behavior and V1 mailbox remain independent.
namespace private_coat_retire_service {
using namespace mgs::private_coat_retire;
constexpr wchar_t StatusEnv[]=L"MODMEE_PRIVATE_COAT_RETIRE_V2";
constexpr wchar_t RequestEnv[]=L"MODMEE_PRIVATE_COAT_REQUEST_V2";
std::mutex lock;
HANDLE status_handle=nullptr,request_handle=nullptr;
StatusWire* status=nullptr;RequestWire* request=nullptr;
Protocol protocol;
std::wstring status_name,request_name;
uintptr_t maker=0;uint32_t maker_key=0;
uint64_t life=0, marker=0, revocation_epoch=0;
void output(){if(status)commit(*status,protocol.status);}
bool still_maker(){return maker && maker_key && bs_in_maker(maker,maker_key);}
void remove_env(const wchar_t* env,const std::wstring& name){
 wchar_t value[96]{};const DWORD n=GetEnvironmentVariableW(env,value,DWORD(std::size(value)));
 if(n&&n<std::size(value)&&name==value)SetEnvironmentVariableW(env,nullptr);
}
template<class T> bool create(const wchar_t* env,const wchar_t* prefix,uint64_t l,
    HANDLE& h,T*& view,std::wstring& name){
 wchar_t n[96]{};
 if(swprintf_s(n,L"Local\\%ls_%08X_%016llX",prefix,static_cast<unsigned>(GetCurrentProcessId()),static_cast<unsigned long long>(l))<0)return false;
 HANDLE made=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,DWORD(sizeof(T)),n);
 if(!made)return false;
 if(GetLastError()==ERROR_ALREADY_EXISTS){CloseHandle(made);return false;}
 void* ptr=MapViewOfFile(made,FILE_MAP_WRITE,0,0,sizeof(T));
 if(!ptr){CloseHandle(made);return false;}
 view=new(ptr) T;h=made;name=n;
 if(!SetEnvironmentVariableW(env,n)){UnmapViewOfFile(view);CloseHandle(h);view=nullptr;h=nullptr;name.clear();return false;}
 return true;
}
}
void private_coat_retire_begin_map(uint64_t v1_life){
 using namespace private_coat_retire_service;
 std::lock_guard<std::mutex> hold(lock);
 if(status||!v1_life)return;
 if(!create(StatusEnv,L"StandInPrivateCoatRetireV2",v1_life,status_handle,status,status_name))return;
 if(!create(RequestEnv,L"StandInPrivateCoatRequestV2",v1_life,request_handle,request,request_name)){
  remove_env(StatusEnv,status_name);UnmapViewOfFile(status);CloseHandle(status_handle);
  status=nullptr;status_handle=nullptr;status_name.clear();return;
 }
 life=v1_life;protocol.begin(life);maker=0;maker_key=0;marker=0;revocation_epoch=1;output();
}
void private_coat_retire_leave_map(){
 using namespace private_coat_retire_service;
 std::lock_guard<std::mutex> hold(lock);
 if(!status)return;
 ++revocation_epoch;protocol.offline(private_coat_bridge::monotonic_ms());output();
 remove_env(StatusEnv,status_name);remove_env(RequestEnv,request_name);
 UnmapViewOfFile(status);UnmapViewOfFile(request);CloseHandle(status_handle);CloseHandle(request_handle);
 status=nullptr;request=nullptr;status_handle=request_handle=nullptr;
 status_name.clear();request_name.clear();maker=0;maker_key=0;life=marker=0;
}
void private_coat_retire_invalidate(){
 using namespace private_coat_retire_service;
 std::lock_guard<std::mutex> hold(lock);
 if(!status)return;
 ++revocation_epoch;protocol.unavailable(private_coat_bridge::monotonic_ms());output();
}
uint64_t private_coat_retire_before(uint32_t item,uintptr_t child){
 using namespace private_coat_retire_service;using namespace mgs::private_coat_retire;
 std::lock_guard<std::mutex> hold(lock);
 if(!status)return 0;
 ++revocation_epoch; // any Layer release invalidates an in-flight stack census
 if(!child||protocol.status[21]>MaxRows){protocol.unavailable(private_coat_bridge::monotonic_ms());output();return 0;}
 bool exact=false;
 for(size_t i=0;i<protocol.status[21];++i){const auto p=row(i);if(uint32_t(protocol.status[p])==item && protocol.status[p+4]==child)exact=true;}
 if(!exact){protocol.unavailable(private_coat_bridge::monotonic_ms());output();return 0;}
 protocol.retire(private_coat_bridge::monotonic_ms());output();
 return ++marker?marker:++marker;
}
void private_coat_retire_after(uint64_t token){
 using namespace private_coat_retire_service;
 std::lock_guard<std::mutex> hold(lock);
 if(!status||!token||token!=marker)return;
 ++revocation_epoch;protocol.retired(private_coat_bridge::monotonic_ms());output(); // Layer record retired, deletion may be deferred as an orphan
}
void private_coat_retire_poll_ack(){
 using namespace private_coat_retire_service;using namespace mgs::private_coat_retire;
 std::lock_guard<std::mutex> hold(lock);
 if(!status||!request||!still_maker())return;
 if(protocol.status[5]!=Retiring&&protocol.status[5]!=Retired&&protocol.status[5]!=Denied&&protocol.status[5]!=Acknowledged)return;
 Request r{};
 if(read(*request,r)&&r[0]!=protocol.seen){
  // No activation on an inactive layer. Only acknowledge observation stopped
  // or reject a write request. Never wait for the consumer.
  if(r[5]==AckStopped||r[5]==WriteRequest){protocol.request(r,private_coat_bridge::monotonic_ms());output();}
 }
}
void private_coat_retire_publish(const mgs::private_coat_mailbox::Snapshot& old){
 using namespace private_coat_retire_service;using namespace mgs::private_coat_retire;using namespace garment_visual;
 const uint64_t now=private_coat_bridge::monotonic_ms();uint64_t collected_epoch=0;
 {
  std::lock_guard<std::mutex> hold(lock);
  if(!status||life!=old[4]||!now)return;
  // This is invoked only after a new committed V1 snapshot. Its owner tick
  // already bounds the complete census to at most one per 100 ms. Do not
  // introduce a second cadence that leaves V2 bound to the prior V1 sequence.
  // All verification and revocation gates below remain mandatory.
  collected_epoch=revocation_epoch;
 }
 if(!mgs::private_coat_mailbox::well_formed(old,old[4],now,Coat,mgs::private_coat::kDonor,mgs::private_coat::kPicture,Receipt)||
    g_cc.open||g_subj.on||!g_stack_clothes||g_wd_outer.failed||!g_wd_outer.selected(g_wear)||
    g_wd_outer.count<1||g_wd_outer.count>int(MaxRows)||old[5]!=31||
    old[7]!=g_load_over_gen||old[8]!=g_load_over_gen||old[28]!=Jason||old[29]!=Jason){private_coat_retire_invalidate();return;}
 Status s=blank(old[4]);s[6]=now;s[7]=old[7];s[8]=old[0];
 s[16]=old[16];s[17]=old[17];s[18]=old[20];s[19]=old[22];s[20]=old[28];s[21]=uint64_t(g_wd_outer.count);
 uintptr_t owner=0;uint32_t owner_key=0;unsigned pins=0;
 const auto me=real_player_ped();
 if(!me.valid()||me.lo!=s[16]||me.hi!=s[17]||real_player_ptr()!=s[18]){private_coat_retire_invalidate();return;}
 bool complete=false;const auto original=capture(me,&complete);
 if(!complete||original.size()<8||original.size()>128||!me.valid()||me.lo!=s[16]||me.hi!=s[17]||
    real_player_ptr()!=s[18]||store_of(s[18])!=s[19]){private_coat_retire_invalidate();return;}
 for(int i=0;i<g_wd_outer.count;++i){
  const auto& a=layers[i];const auto& v=a.view;const auto& pick=g_wd_outer.rows[i];
  const bool pin=pick.extra.h==Coat;
  if(pin){++pins;s[22]=unsigned(i);}
  if(i==0){owner=v.owner;owner_key=v.ownerKey;}
  if(a.phase!=Following||!a.posing||!v.linked||pick.shown!=v.source||
     a.item!=pick.extra||a.base!=pick.base||v.source!=s[18]||!bs_same(v.player,me)||v.load!=g_load_over_gen||
     !owner||!owner_key||v.owner!=owner||v.ownerKey!=owner_key||!bs_in_maker(owner,owner_key)||
     !intact(v)||!ours(a)||!av::attached(v)||!onlyPiece(a)||g_now>=a.until||
     !coat_person::body(entity_model(v.copy),g_lucia_model)||bs_q(bsn::IS_ENTITY_VISIBLE,v.copy)!=1||
     !wd_outer_eligible(pick.base)||std::count(original.begin(),original.end(),pick.base)!=1||contains(original,pick.extra.h)){
       private_coat_retire_invalidate();return;
  }
  if(pin ? !private_coat_layer_eligible(a.item) : (!wd_find(a.item.h)||!wd_outer_eligible(a.item))){
      private_coat_retire_invalidate();return;
  }
  bool read_all=false;const auto child=capture(v.copy,&read_all);
  const uintptr_t dst=store_of(v.model);const auto pose=model_pose::use(i).count.load();
  if(!read_all||child.size()!=1||child[0]!=a.item||!dst||dst==s[19]||!distinctStore(a,dst)||!pose||
     (pin&&(v.copy.lo!=old[18]||v.copy.hi!=old[19]||v.model!=old[21]||dst!=old[23]||old[9]!=pack(a.item.h,a.item.v)||
        old[30]!=pack(a.base.h,a.base.v)||uint32_t(old[31]>>32)!=owner_key))){
      private_coat_retire_invalidate();return;
  }
  const size_t r=row(i);
  s[r]=pack(a.item.h,a.item.v);s[r+1]=pack(a.base.h,a.base.v);
  s[r+2]=v.copy.lo;s[r+3]=v.copy.hi;s[r+4]=v.model;s[r+5]=dst;s[r+6]=Jason;
  s[r+7]=pack(uint32_t(pose),owner_key);s[r+8]=v.load;s[r+9]=pin?2:1;
 }
 if(pins!=1||!verified_stack(s)||real_player_ptr()!=s[18]||store_of(s[18])!=s[19]||g_load_over_gen!=s[7]||!bs_in_maker(owner,owner_key)){
    private_coat_retire_invalidate();return;
 }
 // Recheck the complete original outfit and all exact provider row
 // identities immediately before commit. Any intervening release invalidates
 // the census epoch, even if the released child was not yet in the old table.
 bool final_complete=false;const auto final_original=capture(me,&final_complete);
 if(!final_complete||!std::is_permutation(original.begin(),original.end(),final_original.begin(),final_original.end())||
    g_wd_outer.count!=int(s[21])||g_cc.open||g_wd_outer.failed||g_load_over_gen!=s[7]){
    private_coat_retire_invalidate();return;
 }
 for(size_t i=0;i<s[21];++i){
    const auto& a=layers[i];const auto& v=a.view;const auto& pick=g_wd_outer.rows[i];const size_t r=row(i);
    if(a.phase!=Following||!a.posing||!v.linked||pick.shown!=s[18]||
      pack(a.item.h,a.item.v)!=s[r]||pack(a.base.h,a.base.v)!=s[r+1]||v.copy.lo!=s[r+2]||v.copy.hi!=s[r+3]||
      v.model!=s[r+4]||store_of(v.model)!=s[r+5]||v.source!=s[18]||v.load!=s[7]||
      v.owner!=owner||v.ownerKey!=owner_key||!ours(a)||!intact(v)||!av::attached(v)||!bs_in_maker(owner,owner_key)){
      private_coat_retire_invalidate();return;
    }
 }
 std::lock_guard<std::mutex> hold(lock);
 if(!status||life!=s[4]||revocation_epoch!=collected_epoch)return;maker=owner;maker_key=owner_key;
 Request r{};const bool got=request&&read(*request,r);
 protocol.update(s,got?&r:nullptr,now);output();
}
