// SPDX-License-Identifier: GPL-3.0-or-later
// PRIVATE exact source-first diagnostic: genuine preselected V29 only.
// No editor action, synthetic click, wardrobe write, game save, or new native authority.
namespace f2_coat {
using H=vise::NativeHandle;
constexpr wchar_t ReqEnv[]=L"MODMEE_PRIVATE_COAT_ACTIVATE_V1",StateEnv[]=L"MODMEE_PRIVATE_COAT_ACTSTATE_V1";
constexpr uint64_t ReqMagic=0x31444e414d4d4f43ull, StateMagic=0x3154415453434953ull;
const uint64_t& Jason=mgs::private_coat_mailbox::kJason; // the model of whoever the coat is for
using Words=std::array<uint64_t,16>;
struct Wire {std::atomic<uint64_t> word[16]{};};
static_assert(sizeof(Wire)==128);
enum Phase {Idle,Waiting,Armed,Attaching,Ready,Terminal};
std::mutex mtx;HANDLE rh=nullptr,sh=nullptr;Wire* req=nullptr;Wire* state=nullptr;
std::wstring rn,sn;uint64_t life=0,seen=0,lastTick=0,lastF2=0,lastPoll=0,idleCode=0,idleSaid=0;const char* waitingWhy="";const char* idleWhySaid="";int idleLines=0;
struct Tx {Phase phase=Idle;uint64_t nonce=0,at=0,lo=0,hi=0,load=0,proved=0,lastReady=0,reason=0;uintptr_t actor=0;H owner{};
 uint32_t gen=0;double kick=0;bool frozen=false,addAsked=false,aheadStarted=false,replanned=false,keeper=false;uint64_t retryAt=0,missingAt=0,holdAt=0;int retries=0,holdSaid=0;std::vector<Item> outfit;WearSet selected;} tx;
const auto& coat=private_coat_quick::coat;const auto& anchor=private_coat_quick::anchor;
uint64_t packed(Item x){return uint64_t(x.h)|(uint64_t(x.v)<<32);}
bool frame_valid(const Words& w,uint64_t l,uint64_t now,uint64_t prior){
 return w[0]&&!(w[0]&1)&&w[0]>prior&&w[1]==ReqMagic&&w[2]==1&&w[3]==128&&w[4]==l&&l&&w[6]<=now&&now-w[6]<=(w[5]==1?1000u:30000u)&&
    w[7]&&w[8]&&w[10]==Jason&&w[11]==packed(coat)&&w[12]==packed(anchor)&&!w[13]&&!w[14]&&!w[15]&&
    (w[5]==1||w[5]==2||w[5]==3);
}
// V51: once armed, the same request may show (3) or hide (2) the coat at any time.
bool same_request(const Words& w,Phase phase,uint64_t nonce,uint64_t lo,uint64_t hi){
 return (phase==Armed||phase==Attaching||phase==Ready)&&nonce&&w[7]==nonce&&w[8]==lo&&w[9]==hi;
}
bool release_allowed(const Words& w,Phase phase,uint64_t nonce,uint64_t lo,uint64_t hi){
 return phase==Armed&&w[5]==3&&same_request(w,phase,nonce,lo,hi);
}
// V51: a failed layer is tried again, at most seven times in a row.
bool retry_due(int retries,uint64_t now,uint64_t at){return retries<7&&at&&now>=at;}

bool read(Wire& w,Words& out){auto n=w.word[0].load();if(!n||(n&1))return false;for(int i=0;i<16;++i)out[i]=w.word[i].load();return n==out[0]&&n==w.word[0].load();}
void publish(uint64_t mode,uint64_t why=0,uint64_t idle=0){
 if(!state)return;auto n=state->word[0].load();if(n&1)++n;state->word[0].store(n+1);
 Words v{};v[1]=StateMagic;v[2]=1;v[3]=128;v[4]=life;v[5]=mode;v[6]=private_coat_bridge::monotonic_ms();
 v[7]=tx.nonce;v[8]=tx.lo;v[9]=tx.hi;v[10]=tx.load;v[11]=why;v[12]=packed(coat);v[13]=packed(anchor);v[15]=uint64_t(coat_person::here);if(mode==0&&life)v[14]=idle;
 for(int i=1;i<16;++i)state->word[i].store(v[i]);state->word[0].store(n+2);
}
void stop(uint64_t why){
 // Stop new Layer starts. Normal existing maker release performs cleanup,
 // no stale owner restore or in-game native restoration. After arm keep this
 // exact source's Modmee keeper quiet until game close.
 tx.phase=Terminal;tx.proved=0;tx.reason=why;
 private_coat_bridge_invalidate();
 publish(3,why);logf("private F2 dormant: terminal %llu; close game",static_cast<unsigned long long>(why));
}
bool sameActor(){
 return tx.actor&&tx.load==g_load_over_gen&&tx.owner.valid()&&tx.actor==real_player_ptr()&&
    bs_same(tx.owner,real_player_ped())&&exists(tx.owner)&&ped_ptr_by_handle(tx.owner)==tx.actor&&
    coat_person::body(entity_model(tx.owner),g_lucia_model);
}
bool sameOwner(){return sameActor()&&g_who_played==coat_person::key()&&g_cc_who==coat_person::key();}
// Exact private stock source must not have pending optional Modmee
// source setters, async eyes or a bodyback/standing-lift job. No-op proof
// at arm and on every current owner census; exact owner callbacks below
// remain suppressed until the diagnostic closes.
struct OptionalFacts {bool height=false,colour=false,eyes=false,body=false,jiggle=false;};
bool optional_clear(OptionalFacts f){return !f.height&&!f.colour&&!f.eyes&&!f.body&&!f.jiggle;}
bool no_optional_save(const std::filesystem::path& p){
 std::error_code ec;const bool exists=std::filesystem::exists(p,ec);return !ec&&!exists;
}
const char* optionalWhy="";
bool optionalQuiet(){
 const bool height=g_cfg.stand||g_cfg.frame||g_hl_manual>=0||g_hl_transition||
     g_hlb[0].off.load()!=0;
 bool otherSourceLift=false;
 for(const auto& b:g_hlb)if(b.owner.load()==real_player_ptr()&&b.off.load()!=0)otherSourceLift=true;
 const bool colour=!clothing_rgb::choices.empty()||clothing_rgb::pending.item||clothing_rgb::requested.item||
     !no_optional_save(clothing_rgb::keepPath());
 const auto& player=iris_live::surface::player;const auto& copy=iris_live::surface::copy;
 const bool eyes=iris_live::saved_rgb(coat_person::key())>=0||iris_live::want_of(coat_person::key()).load()!=0||
    !no_optional_save(iris_live::saved_path())||player.entry||copy.entry||player.binding||copy.binding||
    player.save_when_ready||copy.save_when_ready||iris_live::g_ask.on||iris_live::g_preview.on||
    iris_live::surface::visit_ask.on||iris_live::surface::retry.until||
    iris_live::surface::eye_waits||iris_live::surface::visit_waits||
    iris_live::surface::again_player.ask.at>=0||iris_live::surface::again_copy.ask.at>=0;
 const bool body=g_cfg.skin_match!=0||body_preset::job.actor||body_preset::job.put.st==1||
    body_preset::job.delivery.reading()||body_preset::job.delivery.restoring()||
    body_preset::saved.body||body_preset::preview.body||body_preset::active.id.body||
    body_preset::kept.id.body||body_preset::played.id.body||body_preset::transfer.player||
    body_preset::watch.due||body_preset::browsing||!body_preset::ready()||
    (g_cfg.body_back&&(body_preset::rewatch||!body_preset::watch.done||!body_preset::watch.same()));
 const bool jiggle=g_jg_live.load()!=nullptr||g_jg_dirty||jg_any();
 optionalWhy=height||otherSourceLift?"height":colour?"colour":eyes?"eyes":body?"body":jiggle?"jiggle":"";
 return optional_clear({height||otherSourceLift,colour,eyes,body,jiggle});
}
bool stockClean(){
 return !g_cc.open&&!g_subj.on&&!g_pe.on&&!g_wear_cross&&!g_npc_browse&&!g_cc.cmp&&!g_bs_on&&
    !g_bs_sv&&!g_bs_sq&&!g_game_cut&&!in_load()&&!importSwitch.busy()&&!imported::visual::live()&&
    g_bs.st==BodySwap::Off&&g_cfg.additem&&g_cfg.look_service&&g_stack_clothes&&!wd_bare_for(coat_person::key())&&
    !ol_on()&&!gt_active(coat_person::key())&&!game_layers(coat_person::key())&&!game_style_due(coat_person::key())&&
    !g_cfg.enabled&&!g_cfg.body_meshes&&g_cc_size==0&&g_cc.loaded&&!g_cc_dirty&&!g_cc_saving&&!cc_file_blocked&&
    !g_cc_busy&&!g_cc_release.pending&&!g_wd_fitting.current()&&!g_wd_close_fit.actor&&!su_tryon_on()&&
    !g_wd_bake_saved&&!g_wd_exact.who&&!garment::pending()&&g_wd_keep.st!=1&&
    g_wd_slots_done&&wd_kits_ready()&&!g_wd_refresh&&!g_wd_kind_slots.empty()&&who_fresh()&&
    imported::gameFront()&&g_wd_extra_done&&optionalQuiet();
}
const char* stockWhy(){
 if(g_cc.open||g_subj.on||g_pe.on||g_wear_cross||g_npc_browse||g_cc.cmp||g_bs_on||g_bs.st!=BodySwap::Off)return "editor";
 if(g_bs_sv||g_bs_sq)return "game_saving";
 if(g_game_cut||in_load())return "cutscene_or_load";
 if(importSwitch.busy()||imported::visual::live())return "import_busy";
 if(!g_cfg.additem||!g_cfg.look_service||!g_stack_clothes||g_cfg.enabled||g_cfg.body_meshes||g_cc_size!=0)return "config";
 if(wd_bare_for(coat_person::key())||ol_on())return "bare_or_look";
 if(gt_active(coat_person::key())||game_layers(coat_person::key())||game_style_due(coat_person::key()))return "dress_gate";
 if(!g_cc.loaded||g_cc_dirty||g_cc_saving||cc_file_blocked||g_cc_busy||g_cc_release.pending)return "profile_busy";
 if(g_wd_fitting.current()||g_wd_close_fit.actor||su_tryon_on()||g_wd_bake_saved||g_wd_exact.who)return "fitting";
 if(garment::pending()||g_wd_keep.st==1)return "wardrobe_busy";
 if(!g_wd_slots_done||!wd_kits_ready()||g_wd_refresh||g_wd_kind_slots.empty()||!g_wd_extra_done)return "catalogue";
 if(!who_fresh())return "who";
 if(!imported::gameFront())return "background";
 if(!optionalQuiet())return "optional";
 return nullptr;
}
bool modeClean(){return stockClean()&&private_coat_layer_eligible(coat);}
bool selectionExact(){
 for(const auto& [kind,items]:g_wear.kinds)if(kind!=0&&kind!=9&&!items.empty())return false;
 return g_wear.has(9)&&g_wear.kinds.at(9)==std::vector<Item>{anchor}&&
    g_wear.has(0)&&g_wear.kinds.at(0)==std::vector<Item>{coat};
}
bool planExact(){
 const auto& p=g_wd_outer;
 if(!selectionExact())return false;
 return p.count==1&&!p.failed&&p.who==coat_person::key()&&p.load==g_load_over_gen&&
   p.rows[0].base==anchor&&p.rows[0].extra==coat&&p.rows[0].inner==9&&p.rows[0].outer==0&&p.rows[0].depth==1&&
   p.selected(g_wear)&&g_wear.has(9)&&g_wear.kinds.at(9)==std::vector<Item>{anchor}&&
   g_wear.has(0)&&g_wear.kinds.at(0)==std::vector<Item>{coat};
}
bool nativeParity(const std::vector<Item>& cur){
 if(!private_coat_quick::anchorOnly(cur))return false;
 // Same normal current base, view-effective set, merge and hair trim as
 // wardrobe keeper, under strict no-look/no-dress-gate checks; local copies
 // only. Private V29 is stripped by the upstream exact wd_merge rule.
 WearSet fit;
 const WearSet eff=hairwear::visible(coat_person::key(),g_wear,fit);
 if(!eff.has(9)||eff.kinds.at(9)!=std::vector<Item>{anchor}||!eff.has(0)||eff.kinds.at(0)!=std::vector<Item>{coat})return false;
 auto want=wd_merge(wd_main_base(coat_person::key(),cur),eff,false,hairwear::played(coat_person::key()));
 if(hairwear::trim(coat_person::key(),want,eff))return false;
 return private_coat_quick::same(cur,want)&&!contains(want,coat.h);
}
// Prior genuine converted package created in the disposable clone.  No
// arbitrary discovery or command-supplied path, and no fake import result.
#define kJobDir coat_person::job()
struct RegProbe {std::filesystem::path kit;std::atomic<bool> done{false};bool good=false;};
std::shared_ptr<RegProbe> reg;
std::filesystem::path retained_kit(){
 return (imp::kit_dir()/L"ingame"/kJobDir/(std::string("additem-")+mgs::private_coat::kToken)).lexically_normal();
}
bool exact_kit_path(const std::filesystem::path& k){
 try{
    const auto root=imp::kit_dir().lexically_normal();
    const auto expect=(root/L"ingame"/kJobDir/(std::string("additem-")+mgs::private_coat::kToken)).lexically_normal();
    if(k!=expect||!k.is_absolute())return false;
    const auto rel=k.lexically_relative(root);if(rel.empty()||rel.is_absolute()||*rel.begin()==L"..")return false;
    for(const auto& dir:{root,root/L"ingame",root/L"ingame"/kJobDir,k}){
      const auto at=GetFileAttributesW(dir.c_str());
      if(at==INVALID_FILE_ATTRIBUTES||!(at&FILE_ATTRIBUTE_DIRECTORY)||(at&FILE_ATTRIBUTE_REPARSE_POINT)||mgs::is_link(dir))return false;
    }
    const auto fixed=std::filesystem::canonical(k),base=std::filesystem::canonical(root);
    return fixed.lexically_relative(base)==rel;
 }catch(...){return false;}
}
enum RegisterResult{RegWait,RegReady,RegDenied};
// Says which of the checks below refused, once.
RegisterResult regNo(int step){
 static int said=0;if(said!=step){said=step;logf("fur coat: registration refused at check %d %s",step,ai::g_add_why.c_str());}
 return RegDenied;
}
RegisterResult register_exact(){
 if(private_coat_layer_eligible(coat))return RegReady;
 if(ai::added(coat.h)){
    // In the game already, from before the other one was played: only the data of this coat has to be taken up again.
    const auto again=retained_kit();
    if(!exact_kit_path(again))return regNo(2);
    if(!mgs::private_coat::load(again.parent_path()/L"coat.sif"))return regNo(3);
    return private_coat_layer_eligible(coat)?RegReady:RegWait;
 }
 if(tx.addAsked||!g_cfg.import_steps||ai::g_rm.st)return regNo(1);
 // Called only while the source is still stock and owner-thread prearm.
 const auto dir=retained_kit();if(!exact_kit_path(dir))return regNo(2);
 if(!mgs::private_coat::load(dir.parent_path()/L"coat.sif")){
    static bool said=false;if(!said){said=true;logf("fur coat: its data file can't be used: %s",mgs::private_coat::loadWhy);}
    return regNo(3);
 }
 if(!reg){
    if(!ai::ahead::g_kits.empty())return regNo(4);
    auto f=std::make_shared<RegProbe>();f->kit=dir;
    if(!g_prep.give([f]{
       const ai::ahead::Done done{f->done};
       f->good=exact_kit_path(f->kit)&&mgs::private_coat::verify_source(f->kit);
    }))return RegWait;
    reg=f;return RegWait;
 }
 if(reg->kit!=dir||!reg->done)return RegWait;
 if(!reg->good)return regNo(5);
 if(!tx.aheadStarted&&!ai::ahead::g_kits.empty())return regNo(6);
 tx.aheadStarted=true;
 if(!ai::ahead::want(dir,0))return RegWait;
 const auto made=ai::ahead::find(dir);
 if(!made||!made->through||made->only_picture||!made->files||!made->files->done||!made->files->plan_ok||
    !made->files->coat_source_verified||made->files->stamp!=ai::ahead::stamp(dir)||made->files->plan.size()!=1||
    made->files->plan.front().kit!=coat.h||made->files->plan.front().donor!=mgs::private_coat::kDonor||
    !made->copies||!made->copies->done)return regNo(7);
 const auto* copy=made->copy(mgs::private_coat::kBaseStem);
 if(!copy||!copy->coat_copy_verified)return regNo(8);
 // Official local existing kit Add, same as ordinary closed creator Wear
 // preparation. Its own donor/catalog/current resource guards still apply.
 tx.addAsked=true;ai::g_add_why.clear();ai::add(mgs::u8(dir),0,false);
 if(!ai::g_add_why.empty())return regNo(9);
 return private_coat_layer_eligible(coat)?RegReady:RegWait;
}
bool current(bool empty){
 if(!sameOwner()||!modeClean()||!planExact()||g_wd_gen!=tx.gen||g_wd_keep_kick!=tx.kick||
    !wd_set_same(g_wear,tx.selected))return false;
 if(empty&&(garment_visual::active()||g_wd_outer.rows[0].shown||g_bs_tasks.size()||g_bs_orphans.size()))return false;
 bool complete=false;const auto cur=capture(tx.owner,&complete);
 return complete&&private_coat_quick::same(cur,tx.outfit)&&nativeParity(cur);
}
// V51: after arming nothing here ends the session. Saving, alt-tabbing,
// cutscenes and stalls are left to the ordinary garment layer, which
// pauses or rebuilds itself.
bool quiet_keeper(){
 if(!tx.frozen)return false;
 // The keeper stays out of the way while Jason wears the Hazmat. If the
 // game took it off, the keeper may put it back.
 return !tx.keeper&&g_who_played==coat_person::key()&&g_cc_who==coat_person::key();
}
bool frozen_owner(){return tx.frozen&&g_who_played==coat_person::key();}
bool deny_editor_open(){
 if(!tx.frozen)return false;
 logf("private F2 V60: F5 stays closed while the fur coat is in use");
 return true;
}
bool allow_player_coat(){
 return (tx.phase==Attaching||tx.phase==Ready)&&tx.frozen&&g_who_played==coat_person::key()&&g_cc_who==coat_person::key();
}
bool coat_shown(){
 const auto& l=garment_visual::layers[0];
 return g_wd_outer.count==1&&!g_wd_outer.failed&&l.phase==garment_visual::Following&&l.item==coat&&l.base==anchor&&
    l.view.source&&l.view.source==real_player_ptr()&&g_wd_outer.rows[0].shown==l.view.source;
}
void keep_coat(uint64_t now){
 if(g_who_played!=coat_person::key()||g_cc_who!=coat_person::key()||g_cc.open||g_subj.on||in_load()||g_game_cut||!selectionExact())return;
 const auto me=real_player_ped();
 if(!me.valid()||!real_player_ptr())return;
 if(coat_shown()){
  tx.keeper=false;tx.missingAt=0;
  if(now-tx.lastReady>20000)tx.retries=0;
  return;
 }
 if(g_bs_sv||g_bs_sq||!imported::gameFront())return;
 bool full=false;const auto cur=capture(me,&full);
 if(!full||cur.empty())return;
 if(!contains(cur,anchor.h)){
  if(!tx.missingAt)tx.missingAt=now;
  if(!tx.keeper&&now-tx.missingAt>2000){tx.keeper=true;g_wd_yield={};logf("private F2 V60: Hazmat missing, wardrobe keeper may put it back");}
  return;
 }
 tx.missingAt=0;
 if(tx.keeper){if(g_wd_keep.st==1||wd_at_work())return;tx.keeper=false;}
 if(g_wd_yield.holds(real_player_ptr(),g_cc_who,g_load_over_gen)){g_wd_yield={};logf("private F2 V60: Hazmat is back, coat resumes");}
 if(g_wd_outer.failed){
  if(!tx.retryAt){tx.retryAt=now+(tx.retries<2?300:3000);logf("private F2 V60: coat layer failed, retry %d of 7",tx.retries+1);}
  else if(retry_due(tx.retries,now,tx.retryAt)){++tx.retries;tx.retryAt=0;g_wd_outer={};wd_resume_outer();}
 }else if(!g_wd_outer.count&&retry_due(tx.retries,now,tx.retryAt?tx.retryAt:now)){
  ++tx.retries;tx.retryAt=now+3000;wd_resume_outer();
  logf("private F2 V60: coat plan rebuilt (%d)",g_wd_outer.count);
 }else if(g_wd_outer.count)tx.retryAt=0;
}
// V52: first report after 2 s, then every 5 s, then every 30 s.
bool hold_due(uint64_t now,uint64_t from,int said){
 return from&&now>=from&&now-from>=(said<1?2000u:said<12?5000u:30000u);
}
void say_holds(uint64_t now){
 if(!tx.holdAt){tx.holdAt=now;garment_visual::holds={};return;}
 if(!hold_due(now,tx.holdAt,tx.holdSaid)||tx.holdSaid>=200)return;
 const auto& h=garment_visual::holds;
 static constexpr const char* phases[]{"not_started","making_copy","dressing_copy","fitting_copy","following"};
 const int phase=int(garment_visual::layers[0].phase);
 logf("private F2 V60: coat held phase=%s plan=%d failed=%d layer_calls=%u front=%d script=%.1f/%.1f can=%d : %s",
      phase>=0&&phase<5?phases[phase]:"?",g_wd_outer.count,int(g_wd_outer.failed),h.calls,int(imported::gameFront()),
      g_prog_cur,g_prog_best,int(g_prog_can),h.text().c_str());
 ++tx.holdSaid;tx.holdAt=now;garment_visual::holds={};
}
bool proof(uint64_t now){
 using namespace mgs::private_coat_mailbox;
 Snapshot a{};mgs::private_coat_retire::Status b{};
 {std::lock_guard<std::mutex> l(private_coat_bridge::lock);if(!private_coat_bridge::mailbox||!read_stable(*private_coat_bridge::mailbox,a))return false;}
 {std::lock_guard<std::mutex> l(private_coat_retire_service::lock);if(!private_coat_retire_service::status||!mgs::private_coat_retire::read(*private_coat_retire_service::status,b))return false;}
 if(!well_formed(a,life,now,coat.h,mgs::private_coat::kDonor,mgs::private_coat::kPicture,private_coat_bridge::kReceipt))return false;
 if(b[1]!=mgs::private_coat_retire::StatusMagic||b[2]!=mgs::private_coat_retire::Version||b[3]!=sizeof(mgs::private_coat_retire::StatusWire)||
    b[4]!=life||b[5]!=mgs::private_coat_retire::Available||b[6]>now||now-b[6]>250||b[7]!=tx.load||b[8]!=a[0]||b[11]!=0||b[21]!=1||b[22]!=0||
    a[7]!=tx.load||a[9]!=packed(coat)||a[16]!=tx.lo||a[17]!=tx.hi||a[20]!=tx.actor||a[30]!=packed(anchor)||
    b[16]!=a[16]||b[17]!=a[17]||b[18]!=a[20]||b[19]!=a[22]||b[20]!=Jason||b[32]!=a[9]||b[33]!=a[30]||
    b[34]!=a[18]||b[35]!=a[19]||b[36]!=a[21]||b[37]!=a[23]||b[38]!=Jason||
    !uint32_t(b[39])||uint32_t(b[39]>>32)!=uint32_t(a[31]>>32)||b[40]!=tx.load||b[41]!=2)return false;
 for(size_t i=0;i<4;++i)if(b[12+i]!=private_coat_bridge::kReceipt[i])return false;
 return mgs::private_coat_retire::verified_stack(b);
}

// ---- the other character is played and has a coat too
void clear_request();
bool followed=false;uint64_t calm=0;int again_[2]{},waitLines=0;const char* waitSaid="";
// Gives the avatar mod's request back unanswered: it may ask again. False: it is writing just now.
bool request_cleared(){
 auto n=req->word[0].load();if(n&1)return false;
 if(!req->word[0].compare_exchange_strong(n,n+1))return false;
 const uint64_t head[5]{0,ReqMagic,1,128,life};
 for(int i=1;i<16;++i)req->word[i].store(i<5?head[i]:0);
 seen=n+2;req->word[0].store(n+2);return true;
}
void clear_request(){for(int i=0;i<1000&&!request_cleared();++i)YieldProcessor();}
// Not refused for good: something changed under the request (another character, F5, a long scene). At most eight times for each.
void again(uint64_t why){
 auto& n=again_[coat_person::who];
 if(++n>8){stop(why);return;}
 logf("fur coat: starts over (%llu), %d of 8",static_cast<unsigned long long>(why),n);
 tx={};clear_request();idleSaid=0;publish(0);
}
// Changes over once nothing of the old coat is left: no copy, no pose job, no work on its files, for 0.6 s.
void follow(uint64_t now){
 const int to=coat_person::next(g_who_played);
 if(to<0||g_cc_who!=g_who_played){calm=0;return;}
 bool posing=false;for(int i=0;i<WdOuter::limit;++i)if(model_pose::use(i).active.load())posing=true; // not those that stay on the other one
 if(garment_visual::active()||posing||(reg&&!reg->done)||!ai::ahead::g_kits.empty()){calm=0;return;}
 if(!calm)calm=now;
 if(now-calm<600||!request_cleared())return;
 calm=0;tx={};reg.reset();idleSaid=idleCode=0;waitSaid="";
 private_coat_bridge_invalidate();
 private_coat_use(to);
 model_pose::fullPhysicsFault.store(false); // of a copy that is gone
 publish(0);
 logf("fur coat: now for %s",to?"Lucia":"Jason");
}
// A black screen (sleep, a scene, a change of character) is no reason to give a coat up for good: is its entry still the very one
// that was added? Then it counts for the time after it too. Its files and places are checked at every use anyway.
bool renewOne(int p){
 const auto& who=coat_person::people[p];const bool used=p==coat_person::who;
 auto* a=ai::added(who.item);
 if(!a||(used?a->coat_load:garment_visual::known[p].load)==g_load_over_gen||in_load()||!g_wd_extra_done||!g_wd_slots_done)return true;
 if(!used&&!garment_visual::known[p].ok)return true;
 static uint32_t tried[2]{};if(tried[p]==g_load_over_gen)return true;
 bool ok=a->in_cat&&a->kit==who.item&&a->v==coat.v&&a->files.size()==3&&a->held.size()==3&&wd_kind_of(a->kit)==a->kind&&wd_slot(a->kit)==a->place;
 for(const auto& f:a->files){uint32_t handle=0;uint8_t rsc=0;ok=ok&&f.str!=imp::BAD_STR&&ai::slot_get(f.str,&handle,&rsc)&&handle==f.m.raw&&rsc==f.m.rsc;}
 if(!ok)return false; // the game may still be reading: looked at again
 const uint32_t c=coll_new();if(!coll_valid(c))return false;
 bool complete=false,single=false;
 if(coll_insert(c,a->kit,a->v)){const auto got=coll_items(c,&complete);single=complete&&got.size()==1&&got[0]==Item{a->kit,a->v};}
 coll_release(c);tried[p]=g_load_over_gen;const char* name=p?"Lucia":"Jason";
 if(!single){logf("fur coat: the game's list doesn't take %s's any more after the black screen",name);return true;}
 a->coat_load=g_load_over_gen;
 if(used)tx.load=tx.nonce?g_load_over_gen:tx.load;
 if(garment_visual::known[p].ok)garment_visual::known[p].load=g_load_over_gen; // so one can be made for whoever isn't played, too
 logf("fur coat: %s's is still in the game's list after the black screen",name);
 return true;
}
void renew(){for(int p=0;p<2;++p)renewOne(p);}
// Whoever is found in bed (a change of character, for one) keeps the game's bed outfit on after getting up, as long as nobody
// picks clothes, and no fur goes over it. So once they have walked off, the day's clothes count as picked: the avatar covers them anyway.
void outOfBed(){
 static uintptr_t actor=0;static vise::Vec3 from{};static double since=0,next=0;
 const uint32_t who=g_who_played;const auto me=real_player_ptr();
 const bool bed=lastF2&&me&&who&&who==coat_person::key()&&who_fresh()&&shower_active(who)&&g_shower.slot&&g_shower.slot!=ShowerOutfit::key&&
    !g_game_cut&&!in_load()&&!g_cc.open&&!g_subj.on&&!g_bs_sv&&!g_bs_sq&&!g_bs_on&&!g_pe.on&&!un_manual_on();
 if(!bed||me!=actor){actor=bed?me:0;since=g_now;from=bed?coords_of(real_player_ped()):vise::Vec3{};return;}
 if(g_now-since<3||g_now<next)return;
 const auto at=coords_of(real_player_ped());const float x=at.x-from.x,y=at.y-from.y;
 if(!(x*x+y*y>1.f))return;
 next=g_now+10;choose_after_sleep(who);
 if(!g_shower.chosen(who,me,g_load_over_gen))return;
 g_wd_keep_kick=g_now;gt_kick_looks(0);
 logf("fur coat: out of bed, the day's clothes go on");
}
// V50: Windows also marks a press that began and ended between two polls.
// That mark counts only right after a recent poll, with the game in front.
bool f2_seen(short key,uint64_t now,uint64_t previous,bool front){
 if(key&0x8000)return true;
 return (key&1)&&front&&previous&&now>=previous&&now-previous<=500;
}
enum IdleCode:uint64_t{IdleReady=1,IdleNoSelection=2,IdleBusy=3,IdleOutfit=4};
// Same conditions the Waiting phase needs before registration. Read-only.
uint64_t idle_readiness(const char*& why){
 why="";
 if(!g_cc.loaded||g_cc_who!=coat_person::key()||g_who_played!=coat_person::key()){why="owner";return IdleBusy;}
 if(!selectionExact()){why="selection";return IdleNoSelection;}
 if(!stockClean()){why=stockWhy();if(!why)why="stock";return IdleBusy;}
 if(garment_visual::active()||g_bs_tasks.size()||g_bs_orphans.size()){why="other_child";return IdleBusy;}
 if(wd_at_work()||g_now-g_wd_keep_done_at>2.0){why="keeper";return IdleBusy;}
 bool full=false;const auto cur=capture(real_player_ped(),&full);
 if(!full){why="capture";return IdleBusy;}
 if(!nativeParity(cur)){why="outfit";return IdleOutfit;}
 return IdleReady;
}
bool heartbeat_due(uint64_t now,uint64_t last){return now&&(!last||(now>=last&&now-last>=100));}
void tick(){
 if(!req||!state||!life)return;
 const auto now=private_coat_bridge::monotonic_ms();if(!now)return;
 {const SHORT key=step_asks::key(VK_F2);
  if(f2_seen(key,now,lastPoll,(key&1)&&step_asks::front()))lastF2=now;
  lastPoll=now;}
 follow(now);
 Words w{};if(read(*req,w)&&w[0]>seen){
    const auto prior=seen;seen=w[0];
    if(!frame_valid(w,life,now,prior)){if(tx.phase==Idle)clear_request();return;}
    if(w[5]==2){
      if(same_request(w,tx.phase,tx.nonce,tx.lo,tx.hi)){tx.phase=Armed;publish(5);logf("private F2 V60: coat hidden");}
      return;
    }
    if(w[5]==3){
      if(release_allowed(w,tx.phase,tx.nonce,tx.lo,tx.hi)){
        tx.phase=Attaching;tx.at=now;tx.retries=0;tx.retryAt=0;tx.holdAt=0;tx.holdSaid=0;publish(1);logf("private F2 dormant: release exact closed-editor Layer");
      }
      return;
    }
    if(w[5]!=1||tx.phase!=Idle)return;
    tx={};reg.reset();tx.nonce=w[7];tx.at=now;tx.lo=w[8];tx.hi=w[9];tx.owner=real_player_ped();tx.actor=real_player_ptr();tx.load=g_load_over_gen;
    if(!tx.owner.valid()||tx.owner.lo!=tx.lo||tx.owner.hi!=tx.hi||!tx.actor||!sameOwner()){again(1);return;}
    if(!lastF2)lastF2=now; // the avatar mod only asks after F2, and that press may have come before this module was up
    tx.phase=Waiting;publish(1);
 }
 if(!heartbeat_due(now,lastTick))return;lastTick=now;
 renew();outOfBed();
 // A user may press F2 minutes after startup; status0 itself must stay
 // current. Waiting preregistration is also a real pending heartbeat,
 // not a ready proof. Terminal denial stays readable until game close.
 if(tx.phase==Idle){
    const char* why="";idleCode=idle_readiness(why);
    if((idleCode!=idleSaid||strcmp(why,idleWhySaid))&&idleLines<80){idleSaid=idleCode;idleWhySaid=why;++idleLines;
     logf("private F2 V60: idle %llu %s %s",static_cast<unsigned long long>(idleCode),*why?why:"ready",strcmp(why,"optional")?"":optionalWhy);}
    publish(0,0,idleCode);return;}
 if(tx.phase==Terminal){publish(3,tx.reason);return;}
 if(model_pose::fullPhysicsFault.load()){stop(23);return;} // expanded-coat mismatch, terminal/close-only
 if(tx.phase==Waiting){
    publish(1);
    if(now-tx.at>30000){logf("private F2 V60: gave up waiting on %s %s",waitingWhy,optionalWhy);again(6);return;}
    if(strcmp(waitSaid,waitingWhy)&&waitLines<60){waitSaid=waitingWhy;++waitLines;logf("fur coat: waits, %s",waitingWhy);}
    if(!sameActor()||g_cc.open||g_subj.on){again(5);return;}
    if(!sameOwner()||g_game_cut||in_load()){waitingWhy="owner_or_scene";return;}
    // Registration is the genuine existing local kit, before ARM and before
    // any native source mutation. Then ordinary planner from saved selection.
    if(!stockClean()||!selectionExact()||garment_visual::active()||
       g_bs_tasks.size()||g_bs_orphans.size()||wd_at_work()||g_now-g_wd_keep_done_at>2.0){
       const char* why=stockWhy();waitingWhy=why?why:!selectionExact()?"selection":"keeper_or_child";return;}
    bool full=false;auto cur=capture(tx.owner,&full);if(!full||!nativeParity(cur)){waitingWhy="outfit";return;}
    const auto result=register_exact();
    if(result==RegDenied){stop(17);return;}if(result==RegWait){waitingWhy="registration";publish(1);return;}
    if(!modeClean()){waitingWhy="after_registration";return;}
    if(!planExact()){
       if(g_wd_outer.count||tx.replanned){stop(4);return;}
       tx.replanned=true;wd_resume_outer();if(!planExact()){stop(4);return;}
    }
    if(g_wd_outer.rows[0].shown){stop(4);return;}
    tx.outfit=std::move(cur);tx.gen=g_wd_gen;tx.kick=g_wd_keep_kick;tx.selected=g_wear;
    if(!current(true)){waitingWhy="final_check";return;}
    again_[coat_person::who]=0;tx.frozen=true;tx.phase=Armed;tx.proved=now;publish(5);
    logf("private F2 dormant: exact owner armed, real desired wardrobe equal, zero child and no keeper pending");return;
 }
 if(tx.phase==Armed){tx.proved=now;publish(5);return;}
 keep_coat(now);
 tx.proved=now;
 if(coat_shown()){
    if(tx.phase!=Ready){tx.phase=Ready;tx.lastReady=now;logf("private F2 V60: coat attached and following");}
    tx.holdAt=0;tx.holdSaid=0;
    publish(2);
 }else{
    if(tx.phase==Ready){tx.phase=Attaching;tx.at=now;logf("private F2 V60: coat away, waiting for it to return");}
    say_holds(now);
    publish(1);
 }
}
void begin_map(uint64_t l){
 std::lock_guard<std::mutex> lock(mtx);if(req||state||!l)return;
 using private_coat_retire_service::create;using private_coat_retire_service::remove_env;
 if(!create(ReqEnv,L"StandInPrivateCoatActivateV1",l,rh,req,rn))return;
 if(!create(StateEnv,L"StandInPrivateCoatActStateV1",l,sh,state,sn)){
   remove_env(ReqEnv,rn);UnmapViewOfFile(req);CloseHandle(rh);req=nullptr;rh=nullptr;rn.clear();return;}
 model_pose::openSkin(l);
 life=l;seen=lastTick=lastF2=lastPoll=idleCode=idleSaid=0;waitingWhy=idleWhySaid="";idleLines=0;tx={};publish(0);
}
void leave_map(){
 std::lock_guard<std::mutex> lock(mtx);if(!req||!state)return;
 life=0;publish(4);using private_coat_retire_service::remove_env;
 remove_env(ReqEnv,rn);remove_env(StateEnv,sn);UnmapViewOfFile(req);UnmapViewOfFile(state);CloseHandle(rh);CloseHandle(sh);
 req=state=nullptr;rh=sh=nullptr;rn.clear();sn.clear();tx={};reg.reset();
}
}
