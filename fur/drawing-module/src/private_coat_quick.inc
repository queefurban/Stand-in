// SPDX-License-Identifier: GPL-3.0-or-later
// Private F5 shortcut only. All wardrobe mutation goes through the existing
// shop preview/Keep path; never calls additem, ai::put, game renderer APIs or
// a hidden direct-write path. A failed or interrupted draft is not committed.
extern int g_bs_sv,g_bs_sq; // existing story save flags, unknown/active refuses
namespace private_coat_quick {
constexpr int action=939;
Item coat{mgs::private_coat::kItem,0x44e21c90u}; // private_coat_use()
Item anchor{0xfe635241u,0x44e21c90u}; // the character's own suit: private_coat_person()
struct Request {
 bool active=false,enterActivation=false,padActivation=false,inputBaseline=false;
 uint32_t inputSerial=0;
 int arg=-1,page=-1;
 uint32_t load=0,revision=0;
 uintptr_t actor=0,preview=0;
 decltype(real_player_ped()) real{},copy{};
 double since=0,started=0;
 WearSet original{};
 std::vector<Item> outfit;
};
Request pending;
bool enterDown(){
 return (step_asks::key(VK_RETURN)&0x8000)!=0 ||
        (g_cctold.at==g_now && g_cctold.key[VK_RETURN]==CcTold::Down) ||
        (g_now<g_ccfake.key_until && g_ccfake.vk==VK_RETURN);
}
bool padADown(){return (g_cpad.was&cpad::A)!=0;}
bool same(const std::vector<Item>& a,const std::vector<Item>& b){
 return a.size()==b.size() && std::is_permutation(a.begin(),a.end(),b.begin(),b.end());
}
bool onlyChoice(const WearSet& before,const WearSet& after){
 if(!after.has(0) || after.kinds.at(0)!=std::vector<Item>{coat})return false;
 auto a=before,b=after;
 for(auto* map:{&a.kinds,&b.kinds,&a.was,&b.was,&a.base,&b.base})map->erase(0);
 return a.kinds==b.kinds && a.was==b.was && a.base==b.base &&
        a.tattoo_off==b.tattoo_off && a.face==b.face;
}
bool currentContext(){
 return g_cc.open && g_cfg.look_service && g_cfg.additem && g_su_preview &&
        g_stack_clothes && !g_solo_preview && !g_cc.cmp && !g_pe.on &&
        !g_npc_browse && !g_wear_cross && !g_subj.cross && g_subj.on &&
        g_cc_who==coat_person::key() && g_who_played==coat_person::key() &&
        g_subj.real_who==coat_person::key() && g_wd_slots_done && !g_game_cut &&
        !in_load() && !g_bs_on && !g_bs_sv && !g_bs_sq && !g_cc_busy &&
        !g_wd_bake_saved && !g_ccm.st && !tb_busy() && !finder_ui::box.active &&
        !cc_file_blocked && !g_wd_fitting.current() &&
        real_player_ptr() && g_subj.ptr && g_doll.ptr==g_subj.ptr &&
        real_player_ptr()!=g_subj.ptr && g_cc_who==g_game_open_who &&
        g_cc.page==P_WD-3 && g_wd_sel[3]==0;
}
bool actorCurrent(const Request& p) {
 if(!currentContext() || p.page!=g_cc.page || p.load!=g_load_over_gen ||
    p.actor!=real_player_ptr() || p.preview!=g_subj.ptr || p.since!=g_subj.since ||
    !bs_same(p.real,real_player_ped()) || !bs_same(p.copy,g_subj.h) ||
    !exists(p.real) || !exists(p.copy) || ped_ptr_by_handle(p.real)!=p.actor ||
    ped_ptr_by_handle(p.copy)!=p.preview || !coat_person::body(entity_model(p.real),g_lucia_model) ||
    !coat_person::body(entity_model(p.copy),g_lucia_model) || !private_coat_layer_eligible(coat)) return false;
 return true;
}
bool anchorOnly(const std::vector<Item>& outfit) {
 if(outfit.empty() || outfit.size()>64 ||
    std::count(outfit.begin(),outfit.end(),anchor)!=1 ||
    std::count_if(outfit.begin(),outfit.end(),[](Item x){return x.h==anchor.h;})!=1 || contains(outfit,coat.h) ||
    !wd_outer_eligible(anchor) || wd_kind_of(anchor.h)!=9)return false;
 for(auto x:outfit) {
    if(x==anchor)continue;
    const auto k=wd_kind_of(x.h);
    if(k>=0 && wd_additive(k) && (wd_one_piece_pair(9,k) || k==9))return false;
 }
 return true;
}
int exactRow(const CcView& v) {
 int at=-1;
 for(int i=0;i<int(v.rows.size());++i){
    auto& r=v.rows[i];
    if(r.act!=A_WD_PIECE || !wd_arg_ok(r.arg) || wd_arg_item(r.arg)!=coat ||
       wd_arg_kind(r.arg)!=0)continue;
    if(at!=-1)return -1;
    at=i;
 }
 return at;
}
bool ownsDraftRevision(const Request& p) {
 return g_cc.open && p.actor==real_player_ptr() && p.preview==g_subj.ptr &&
        p.load==g_load_over_gen && p.since==g_subj.since && p.page==g_cc.page &&
        g_sup.active() && g_sup.piece==p.arg && g_sup.page==p.page &&
        g_sup.draft_revision==p.revision && g_wd_gen==p.revision &&
        g_sup.committed(su_owner());
}
bool ownDraft(const Request& p){return ownsDraftRevision(p) && onlyChoice(p.original,g_wear);
}
void cancel(const char* why) {
 const auto p=std::move(pending);pending={};
 if(ownsDraftRevision(p))su_prev_back(why);
 if(g_cc.open)g_cc_note=std::string("Private coat: ")+why+". Nothing else was requested.";
 logf("private coat quick: cancelled (%s)",why);
}
void begin(){
 if(pending.active){cancel("cancelled by another request");return;}
 if(!currentContext() || su_tryon_on() || g_wd_outer.count ||
    g_wd_changed_in_subj || g_wd_close_fit.actor || !private_coat_layer_eligible(coat) ||
    !g_wear.has(9) || g_wear.kinds.at(9)!=std::vector<Item>{anchor} ||
    (g_wear.has(0) && !g_wear.kinds.at(0).empty())) {
   g_cc_note="Private coat: first keep exact teal Hazmat, close F5, reopen Tops with Layered and no other draft.";return;
 }
 bool realComplete=false,copyComplete=false;
 const auto real=real_player_ped(),copy=g_subj.h;
 auto outfit=capture(real,&realComplete);
 const auto preview=capture(copy,&copyComplete);
 if(!realComplete || !copyComplete || !anchorOnly(outfit) || !same(outfit,preview)){
   g_cc_note="Private coat: wait for the complete matching Hazmat outfit. Remove other clothing layers first.";return;
 }
 CcView v;cc_build(v);
 const int at=exactRow(v);
 if(at<0 || v.rows[at].on){
   g_cc_note="Private coat: exact available V29 Tops card required.";return;
 }
 Request p;
 p.arg=v.rows[at].arg;p.page=g_cc.page;p.load=g_load_over_gen;
 p.actor=real_player_ptr();p.preview=g_subj.ptr;p.real=real;p.copy=copy;
 p.enterActivation=enterDown();p.padActivation=padADown();
 p.since=g_subj.since;p.started=g_now;p.original=g_wear;p.outfit=std::move(outfit);
 if(!actorCurrent(p)){g_cc_note="Private coat: owner changed; no request.";return;}
 g_cc.sel=at;
 // The actual normal F5 hover/click path binds and hides the temporary
 // selection from autosave. Do not use a constructed/fake item row.
 const bool started=su_preview_click(v,at);
 p.revision=g_wd_gen;
 if(!started || !ownDraft(p)){
   if(g_sup.active() && g_sup.piece==p.arg && g_sup.page==p.page)su_prev_back("private coat shortcut refused");
   g_cc_note="Private coat: the normal preview did not accept this exact choice.";return;
 }
 p.active=true;pending=std::move(p);
 logf("private coat quick: user requested exact V29 over teal Hazmat; wait for verified preview");
 g_cc_note="Private coat: fitting. It will keep and close F5 only when verified. Any other input cancels.";
}
bool poll(bool front,bool input){
 if(!pending.active)return false;
 auto& p=pending;
 const bool current=front && actorCurrent(p);
 bool complete=false,previewComplete=false;
 if(current){
    bool a=false,b=false;
    const auto real=capture(p.real,&a),copy=capture(p.copy,&b);
    complete=a && same(real,p.outfit) && anchorOnly(real);
    previewComplete=b && same(copy,p.outfit);
 }
 const bool draft=ownDraft(p);
 const bool choice= draft && g_wd_outer.count==1 && !g_wd_outer.failed &&
    g_wd_outer.selected(g_wear) && g_wd_outer.rows[0].base==anchor &&
    g_wd_outer.rows[0].extra==coat;
 const bool fitted=choice && previewComplete && g_wd_outer.confirmed(p.preview,coat.h);
 const auto result=mgs::private_coat_quick::decide({p.active,current,draft,complete,choice,fitted,input,g_now-p.started});
 if(result==mgs::private_coat_quick::Decision::Cancel){cancel("preview interrupted, changed, or timed out");return false;}
 if(result==mgs::private_coat_quick::Decision::Wait)return false;
 CcView v;cc_build(v);
 const int at=exactRow(v);
 if(at<0 || v.rows[at].arg!=p.arg || g_cc.sel!=at || !ownDraft(p) ||
    !actorCurrent(p) || !g_wd_outer.confirmed(p.preview,coat.h)){
    cancel("the actual coat card or fit changed");return false;
 }
 cc_input_poll(); // same official foreground input census immediately before Keep
 if(!p.inputBaseline || p.inputSerial!=g_tb_any_in.load(std::memory_order_relaxed) || !cc_front()){
   cancel("new editor input before Keep");return false;
 }
 const auto accepted=p;
 pending={};
 // The ordinary Keep action owns its existing save/undo transaction.
 cc_press(v.rows[at],-1);
 if(su_tryon_on() || !onlyChoice(accepted.original,g_wear)){
   g_cc_note="Private coat: normal Keep did not complete. F5 remains open.";
   logf("private coat quick: Keep refused; no auto-close");
   return false;
 }
 // A Keep is authorized, but auto-close is authorized only if the exact
 // accepted selection remains current and the existing close fitter has
 // nothing missing. Revalidate after the normal Keep path; never leave a
 // generic queued close that could silently follow a different edit.
 if(!g_cc.open || accepted.load!=g_load_over_gen || accepted.actor!=real_player_ptr() ||
    accepted.preview!=g_subj.ptr || accepted.since!=g_subj.since ||
    !bs_same(accepted.real,real_player_ped()) || !bs_same(accepted.copy,g_subj.h) ||
    !exists(accepted.real) || !exists(accepted.copy) ||
    ped_ptr_by_handle(accepted.real)!=accepted.actor || ped_ptr_by_handle(accepted.copy)!=accepted.preview) {
   g_cc_note="Private coat: owner changed after Keep. F5 stays open.";
   return false;
 }
 bool ra=false,ca=false;
 const auto liveReal=capture(accepted.real,&ra),liveCopy=capture(accepted.copy,&ca);
 if(!ra || !ca || !same(liveReal,accepted.outfit) || !same(liveCopy,accepted.outfit) ||
    !private_coat_layer_eligible(coat) || !g_wd_outer.confirmed(accepted.preview,coat.h) ||
    (g_wd_fitting.current() && g_wd_fitting.missing(liveCopy)) || g_wd_close_fit.actor) {
   g_cc_note="Private coat: Keep was requested but the exact fit must be checked again. F5 stays open.";
   logf("private coat quick: final fit changed; no automatic close");
   return false;
 }
 logf("private coat quick: exact preview verified; ordinary Keep accepted; requested standard F5 close");
 if(g_wd_close_fit.take(true))cc_toggle();
 else {
   // Remove only the close request just armed by this exact call. The
   // normal fitting transaction remains authoritative and can be kept
   // or cancelled by the user. No deferred shortcut after this point.
   if(g_wd_close_fit.actor==accepted.preview &&
      g_wd_close_fit.who==coat_person::key() && g_wd_close_fit.load==accepted.load &&
      g_wd_close_fit.gen==g_wd_gen)g_wd_close_fit={};
   g_cc_note="Private coat: normal fitting requested more time. F5 stays open.";
 }
 return true;
}
// Never let a fresh physical input race a queued Keep. Only the initiating
// Enter/A, held from the exact shortcut press, may be ignored until release.
// Skip normal editor actions for that one held/release edge: otherwise the
// normal card's Enter/A could Keep before its actual fit has been confirmed.
bool pollInput(bool front,bool panelInput,const CcPadHit& ph){
 if(!pending.active)return false;
 const bool releaseGuard=pending.enterActivation || pending.padActivation;
 const bool other=panelInput || cc_rows_down(ph,pending.enterActivation,pending.padActivation,true) ||
   ph.turn!=0 || ph.zoom!=0;
 if(other || !front)return poll(front,true);
 if(releaseGuard){
   if(!actorCurrent(pending) || !ownDraft(pending) || g_now-pending.started>1.){
      cancel("activation release interrupted");return false;
   }
   pending.enterActivation=pending.enterActivation && enterDown();
   pending.padActivation=pending.padActivation && padADown();
   return true; // this activation alone cannot be a second Keep
 }
 // One neutral tick absorbs only the initiating click/key release. From
 // then on even a short physical input between key polls changes the
 // existing editor input serial and cancels the exact draft.
 const auto serial=g_tb_any_in.load(std::memory_order_relaxed);
 if(!pending.inputBaseline){
   pending.inputBaseline=true;pending.inputSerial=serial;return true;
 }
 if(serial!=pending.inputSerial)return poll(front,true);
 return poll(front,false);
}
}
// Declared before cc_press, implemented only in the private candidate.
