// Each independently fitted garment has one verified, clothing-only copy.
#ifdef MODMEE_PRIVATE_COAT_LAYER
const char* private_coat_refusal(Item x);
#endif
namespace garment_visual {
using H=vise::NativeHandle;
namespace av=imported::visual;
enum Phase { Idle, Spawning, Dress, Confirm, Following };
struct Layer {
    Phase phase=Idle;
    SpawnTask spawn{};
    av::View view{};
    WdPut request{};
    Item item{},base{};
    uint64_t model=0;
    double until=0,audit=0,seen=0;
    double checkOwner=0;
    unsigned poses=0,observed=0,samples=0;
    double quiet=0;
    bool posing=false;
    int depth=0;
    uintptr_t fitStore=0;
    struct Control { float value=0; unsigned attempts=0; };
    Control controls[std::size(CC_NAMES)]{};
    int lastMatched=-1;
    double nextFit=0;
} layers[WdOuter::limit];
#ifdef MODMEE_LOCAL_GARMENTS
#include "garment_worn.inc"
#endif
bool active(){
    for(auto& a:layers)if(a.phase!=Idle)return true;
    return false;
}

bool ours(const Layer& layer) {
    const auto& v=layer.view;
    return v.copy.valid() && v.model && v.model!=v.source && v.model!=real_player_ptr() &&
           v.model!=g_subj.ptr && !bs_same(v.copy,real_player_ped()) && !bs_same(v.copy,v.player) &&
           exists(v.copy) && ped_ptr_by_handle(v.copy)==v.model && bs_same(entity_guid(v.model),v.copy) &&
           entity_model(v.copy)==layer.model && g_editor_peds.count(v.model);
}
bool intact(const av::View& v);
bool onlyPiece(const Layer& layer);
bool clock_paused();

// ---- the coat of the character who isn't played just now
struct Stay {Layer layer{};int channel=-1,outer=-1;double next=0,back=0;bool shown=false,paused=false;};
Stay stays[2];
// What each one's coat is, once it was on in this load: enough to make it anew for whoever isn't played.
struct Known {Item item{},base{};int depth=0,outer=-1;uint32_t load=0;bool ok=false;} known[2];
struct Make {Layer layer{};int channel=-1;double next=0;int tries=0;uintptr_t tried=0;const char* wait=nullptr;double since=0;bool said=false;} making[2];
void makeDrop(int p,const char* why);
void syncFit(Layer& a);
int stayPerson(uint32_t lead){for(int i=0;i<2;++i)if(coat_person::people[i].key==lead)return i;return -1;}
bool stayThere(const av::View& v){
    return v.source && v.player.valid() && exists(v.player) && ped_ptr_by_handle(v.player)==v.source && bs_same(entity_guid(v.source),v.player);
}
void stayDrop(int p,const char* why){
    auto& s=stays[p];auto& a=s.layer;
    if(a.phase==Idle)return;
    const auto v=a.view;
    auto& pose=model_pose::clothes[s.channel];
    pose.stop();pose.staying.store(false);
    if(!g_load_black&&!g_load_screen && ours(a)){ // also after a black screen: all of it goes by the game's own handles
        bs_vis(v.copy,false);
        H child=v.copy;bool gone=false;
        if(bs_in_maker(v.owner,v.ownerKey)){if(v.linked)av::detach(v);gone=delete_ped_checked(child);}
        if(!gone && g_bs_orphans.size()<32)g_bs_orphans.push_back({v.copy,v.owner,g_now,v.ownerKey,0,false});
    }
    if(v.model)g_editor_peds.erase(v.model);
    logf("fur coat: off %s, who isn't played (%s)",p?"Lucia":"Jason",why);
    s={};
}
void staysDrop(const char* why){for(int p=0;p<2;++p)stayDrop(p,why);}
// The other character is played now: this finished coat stays where it is. False: it has to go the usual way.
bool stayPark(Layer& a){
    const auto& v=a.view;
    if(!coat_person::is_coat(a.item.h)||a.phase!=Following||!a.posing||!v.linked||g_cc.open||in_load()||g_load_black||g_load_screen||
       v.load!=g_load_over_gen||(v.source==real_player_ptr()&&g_who_played==v.lead))return false;
    const int p=stayPerson(v.lead);
    for(int k=0;k<2;++k)makeDrop(k,"the other one is played now");
    if(p<0||!stayThere(v)||!story_model(v.lead,v.source)||!ours(a)||bs_q(bsn::IS_ENTITY_DEAD,v.player)!=0)return false;
    stayDrop(p,"a newer one");
    const int free=model_pose::spare(stays[0].channel,stays[1].channel);
    if(free<0)return false;
    auto& s=stays[p];
    s.layer=a;s.channel=model_pose::channelOf[0];s.outer=model_pose::clothes[s.channel].links.layerKind;s.shown=true; // not from the outfit list: that is already empty here
    model_pose::clothes[s.channel].staying.store(true);model_pose::channelOf[0]=free;
    known[p]={s.layer.item,s.layer.base,s.layer.depth,s.outer,v.load,true};making[p].tries=0;making[p].next=0;
    logf("fur coat: stays on %s",p?"Lucia":"Jason");
    return true;
}
// Played again: the coat that is still on is used, nothing is made anew.
bool stayAdopt(Layer& a,const WdOuter& set){
    const int p=stayPerson(g_who_played);
    if(p<0||p!=coat_person::who)return false;
    makeDrop(p,"played now");
    auto& s=stays[p];
    if(s.layer.phase==Idle)return false;
    const auto& x=set.rows[0];const auto& v=s.layer.view;
    if(set.count!=1||s.layer.item!=x.extra||s.layer.base!=x.base||s.layer.depth!=x.depth||s.outer!=x.outer||v.lead!=g_cc_who||
       v.load!=g_load_over_gen||!intact(v)||!ours(s.layer)||!onlyPiece(s.layer)||!av::attached(v)){stayDrop(p,"doesn't fit any more");return false;}
    if(!s.shown)bs_vis(v.copy,true);
    a=s.layer;model_pose::channelOf[0]=s.channel;model_pose::clothes[s.channel].staying.store(false);s={};
    a.audit=0;a.checkOwner=0;a.nextFit=0;a.fitStore=0;a.quiet=0;a.seen=g_now;a.until=g_now+2.;
    a.poses=a.observed=model_pose::use(0).count.load();a.samples=model_pose::use(0).captures.load();
    logf("fur coat: %s has it on already",p?"Lucia":"Jason");
    return true;
}
// The other one got a new body (the game does that when they meet up), or lost the coat some other way: a new one, made like the played one's.
void makeDrop(int p,const char* why){
    auto& m=making[p];auto& a=m.layer;
    if(a.phase==Idle)return;
    const auto v=a.view;
    if(m.channel>=0){auto& pose=model_pose::clothes[m.channel];pose.stop();pose.staying.store(false);}
    if(a.spawn.active && g_bs_tasks.size()<8)g_bs_tasks.push_back(a.spawn);
    if(!g_load_black&&!g_load_screen){
        if(v.load==g_load_over_gen && a.request.st && stream_current(a.request.coll,a.request.req))a.request.drop();
        if(ours(a)){
            bs_vis(v.copy,false);
            H child=v.copy;bool gone=false;
            if(bs_in_maker(v.owner,v.ownerKey)){if(v.linked)av::detach(v);gone=delete_ped_checked(child);}
            if(!gone && g_bs_orphans.size()<32)g_bs_orphans.push_back({v.copy,v.owner,g_now,v.ownerKey,0,false});
        }
    }
    if(v.model)g_editor_peds.erase(v.model);
    ++m.tries;m.next=g_now+(m.tries<3?3.:m.tries<6?15.:60.);m.channel=-1;a={};
    logf("fur coat: not made for %s, who isn't played (%s), try %d",p?"Lucia":"Jason",why,m.tries);
}
bool makerSteady();
// Why the other one has no coat yet, said once for each new reason.
void makeSay(int p,const char* wait,int there=-1){
    auto& m=making[p];static int lines=0;
    if(wait!=m.wait){m.wait=wait;m.since=g_now;m.said=false;return;}
    if(m.said||g_now-m.since<2.||lines>=80)return; // only what has held for two seconds: some of these come and go with every look
    ++lines;m.said=true;
    logf("fur coat: %s, who isn't played, has none: %s (%d there)",p?"Lucia":"Jason",wait,there);
}
void makeTick(int p){
    auto& m=making[p];auto& a=m.layer;auto& v=a.view;const auto& k=known[p];const auto& who=coat_person::people[p];
    const bool may=stays[p].layer.phase==Idle && k.ok && k.load==g_load_over_gen && g_who_played && g_who_played!=who.key &&
        g_who_played==g_cc_who && layers[0].phase==Following && coat_person::is_coat(layers[0].item.h) && !g_cc.open && !g_subj.on && !g_wear_cross && !g_game_cut;
    if(!may){
        if(stays[p].layer.phase!=Idle||g_who_played==who.key)making[p].wait=nullptr;
        else if(k.ok&&a.phase==Idle)makeSay(p,k.load!=g_load_over_gen?"another load":g_who_played!=g_cc_who?"wardrobe of the other one":layers[0].phase!=Following?"first the one who is played":
            !coat_person::is_coat(layers[0].item.h)?"the played one wears no coat":g_game_cut?"a scene":g_wear_cross?"clothes change hands":"the editor");
        makeDrop(p,"not the moment");return;
    }
    if(in_load()||g_bs_sv||g_bs_sq||!imported::gameFront()||clock_paused())return;
    if(a.phase==Idle){
        if(g_now<m.next)return;
        m.next=g_now+.1; // makerSteady wants three looks, each within 0.25 s of the last
        if(const char* no=!prog_frequent()?"no steady script":g_bs_tasks.size()>=6?"many copies on the way":g_bs_orphans.size()>=30?"many copies to clear away":!makerSteady()?"the script that makes copies isn't steady":!imported::allowed()?"scene, save or editor":nullptr){makeSay(p,no);return;}
        // The game may hold several of them for a while (a new body, the old one not gone yet): the one that is there, alive, seen, near and dressed.
        const auto me=real_player_ped();const auto here=coords_of(me);uintptr_t ptr=0;H ped{};int n=0,all=0;const char* wait="not in the world";
        for(const uint64_t model:{who.model,p==1&&g_lucia_model!=who.model?g_lucia_model:0ull})if(model)
            for(const auto& [q,h]:g_lead_scan.find(model,me)){
                if(!q||q==real_player_ptr()||q==ptr)continue;
                if(const auto it=g_editor_peds.find(q);it!=g_editor_peds.end()&&(it->second<=0||g_now<it->second))continue;
                ++all;
                av::View c;c.source=q;c.player=h;c.lead=who.key;c.load=g_load_over_gen;
                if(!stayThere(c)||!story_model(c.lead,q)){wait="not sure it is them";continue;}
                if(bs_q(bsn::IS_ENTITY_DEAD,h)!=0){wait="dead";continue;}
                if(bs_q(bsn::IS_ENTITY_VISIBLE,h)!=1){wait="hidden by the game";continue;}
                const auto at=coords_of(h);const float dx=at.x-here.x,dy=at.y-here.y,dz=at.z-here.z,far2=dx*dx+dy*dy+dz*dz;
                if(!std::isfinite(far2)||far2>40.f*40.f){wait="more than 40 m away";continue;}
                bool full=false;const auto worn=capture(h,&full);
                if(!full){wait="clothes not readable";continue;}
                if(!contains(worn,k.base.h)){wait="other clothes";continue;}
                if(contains(worn,k.item.h)){wait="wears a coat of the game's";continue;}
                ptr=q;ped=h;++n;
            }
        if(n>1)wait="two of them";
        if(n!=1){
            makeSay(p,wait,all);return;
        }
        m.wait=nullptr;
        if(ptr!=m.tried){m.tried=ptr;m.tries=0;}
        v={};v.source=ptr;v.player=ped;v.lead=who.key;v.load=g_load_over_gen;
        auto pos=coords_of(ped);
        a.model=p==0?CC_DOLL_JASON:CC_DOLL_MODEL;
        if(!model_loaded(a.model)){request_model(a.model);return;}
        pos.z-=2.f;
        const auto why=spawn_ped(a.model,pos,0.f,a.spawn);
        if(!why.empty()){makeSay(p,"the game makes no copy");return;}
        a.item=k.item;a.base=k.base;a.depth=k.depth;a.until=g_now+6.;a.seen=g_now;a.phase=Spawning;
        v.owner=a.spawn.prog;v.ownerKey=a.spawn.key;bs_maker_note(v.owner,v.ownerKey);
        logf("fur coat: one more for %s, who isn't played",p?"Lucia":"Jason");
        return;
    }
    if(g_now>a.until){makeDrop(p,"took too long");return;}
    if(!stayThere(v)){makeDrop(p,"gone from the world");return;}
    if(!bs_in_maker(v.owner,v.ownerKey))return;
    if(a.phase==Spawning){
        H h{};const int r=spawn_poll(a.spawn,h,10.);
        if(!r)return;
        if(r<0||!h.valid()||!exists(h)||bs_same(h,real_player_ped())||bs_same(h,v.player)||entity_model(h)!=a.model){makeDrop(p,"unverified copy");return;}
        const auto dest=ped_ptr_by_handle(h);
        if(!dest||dest==v.source||dest==real_player_ptr()||dest==g_subj.ptr||dest==g_doll.ptr||(g_editor_peds.count(dest)&&g_editor_peds.at(dest)<=0)||
           !bs_same(entity_guid(dest),h)){makeDrop(p,"copy identity");return;}
        v.copy=h;v.model=dest;g_editor_peds[dest]=0;
        bs_vis(h,false);ent_call(nat::FREEZE_ENTITY_POSITION,h,1);ent_call(nat::SET_ENTITY_INVINCIBLE,h,1);
        ent_call(nat::SET_ENTITY_COMPLETELY_DISABLE_COL,h,0,1);bs_col(h,false);
        if(!a.request.ask({a.item},nullptr)){makeDrop(p,"item request refused");return;}
        a.phase=Dress;return;
    }
    if(!ours(a)){makeDrop(p,"copy changed");return;}
    if(a.phase==Dress){
        const int result=a.request.poll(v.copy);
        if(result<0)makeDrop(p,"dress rejected");
        else if(result){a.phase=Confirm;a.audit=g_now+.08;}
        return;
    }
    if(g_now>=a.audit){
        a.audit=g_now+.1;
        if(!onlyPiece(a))return;
        if(!a.posing){
            if(!site_ok(S_SKEL_UPDATE)||!site_ok(S_BONE_ID_TO_IDX)||!st_hook_install().empty()){makeDrop(p,"pose service unavailable");return;}
            m.channel=model_pose::spare(stays[0].channel,stays[1].channel);
            if(m.channel<0){makeDrop(p,"no pose channel");return;}
            if(!av::moveCopy(v)||!av::linkCopy(v)){makeDrop(p,"attachment refused");return;}
            v.linked=true;st_hook_attach();
            auto& pose=model_pose::clothes[m.channel];pose.staying.store(true);pose.person.store(p);pose.ownFault.store(false);
            a.poses=pose.count.load();a.posing=true;
        }
        if(!av::attached(v)){makeDrop(p,"attachment lost");return;}
    }
    if(!a.posing)return;
    auto& pose=model_pose::clothes[m.channel];
    if(pose.fault().load()){makeDrop(p,"its pose was refused");return;}
    if(!pose.sample(v.source,v.model,k.outer,a.depth,true)||pose.count.load()==a.poses||!onlyPiece(a))return;
    const auto src=store_of(v.source),dst=store_of(v.model);
    if(!src||!dst||src==dst||dst==store_of(real_player_ptr())||dst==store_of(layers[0].view.model)){makeDrop(p,"copy/store not distinct");return;}
    syncFit(a);
    a.phase=Following;
    auto& s=stays[p];s={};s.layer=a;s.channel=m.channel;s.outer=k.outer;s.shown=false; // shown as soon as the avatar's skin is there
    m.channel=-1;m.tries=0;m.next=0;a={};
    logf("fur coat: made for %s, who isn't played",p?"Lucia":"Jason");
}
void staysTick(){
    for(int p=0;p<2;++p)makeTick(p);
    for(int p=0;p<2;++p){
        auto& s=stays[p];auto& a=s.layer;
        if(a.phase==Idle)continue;
        const auto& v=a.view;
        if(v.load!=g_load_over_gen||s.paused){
            // Sleeping, or a load: nothing moves the coat meanwhile. Afterwards it only goes on if both are still the very same.
            if(!s.paused){s.paused=true;s.back=0;model_pose::clothes[s.channel].stop();}
            if(in_load()||g_load_black||g_load_screen||g_bs_sv||g_bs_sq){s.back=0;continue;}
            if(!s.back)s.back=g_now+1.5;
            if(g_now<s.back)continue;
            if(!stayThere(v)||!story_model(v.lead,v.source)||!ours(a)||!av::attached(v)||!onlyPiece(a)){stayDrop(p,"a black screen");continue;}
            a.view.load=known[p].load=g_load_over_gen;s.paused=false;s.back=0;s.next=0;
            logf("fur coat: still on %s after the black screen",p?"Lucia":"Jason");
        }
        if(g_now<s.next||in_load()||g_bs_sv||g_bs_sq||!imported::gameFront())continue;
        s.next=g_now+.2;
        auto& pose=model_pose::clothes[s.channel];
        if(!stayThere(v)){stayDrop(p,"gone from the world");continue;}
        if(!ours(a)||!av::attached(v)){stayDrop(p,"the copy changed");continue;}
        if(bs_q(bsn::IS_ENTITY_DEAD,v.player)!=0){stayDrop(p,"dead");continue;}
        if(pose.fault().load()){stayDrop(p,"its pose was refused");continue;}
        bool full=false;const auto worn=capture(v.player,&full);
        if(full && !worn.empty() && !contains(worn,a.base.h)){stayDrop(p,"other clothes");continue;}
        pose.sample(v.source,v.model,s.outer,a.depth,true);
        // The avatar was switched off, or isn't on this one any more: no hairs without their skin.
        const bool skin=pose.skinAge()<1000;
        if(skin!=s.shown){s.shown=skin;bs_vis(v.copy,skin);logf("fur coat: %s on %s, who isn't played",skin?"shown":"hidden",p?"Lucia":"Jason");}
    }
}
void releaseOne(int i,const char* why) {
    auto& a=layers[i];
    if(a.phase==Idle)return;
#ifdef MODMEE_PRIVATE_COAT_LAYER
    const auto retirement=private_coat_retire_before(a.item.h,a.view.model); // notification before existing release
    if(coat_person::is_coat(a.item.h))private_coat_bridge_invalidate();
#endif
#ifdef MODMEE_LOCAL_GARMENTS
    mirrors[i].detach();
#endif
    if(i==0 && stayPark(a)){g_wd_outer.rows[0].shown=0;a={};private_coat_retire_after(retirement);return;}
    const auto v=a.view;
    g_wd_outer.rows[i].shown=0;
    if(a.posing)model_pose::use(i).stop();
    if(a.spawn.active && g_bs_tasks.size()<8)g_bs_tasks.push_back(a.spawn);
    if(!g_load_black&&!g_load_screen && v.load==g_load_over_gen){
        if(a.request.st && stream_current(a.request.coll,a.request.req))a.request.drop();
        if(ours(a)){
            bs_vis(v.copy,false);
            H child=v.copy;
            bool gone=false;
            if(bs_in_maker(v.owner,v.ownerKey)){
                if(v.linked)av::detach(v);
                gone=delete_ped_checked(child);
            }
            if(!gone && g_bs_orphans.size()<32)
                g_bs_orphans.push_back({v.copy,v.owner,g_now,v.ownerKey,0,false});
        }
    }
    if(v.model)g_editor_peds.erase(v.model);
    logf("fabric: released %08x (%s)",a.item.h,why);
    a={};
#ifdef MODMEE_PRIVATE_COAT_LAYER
    private_coat_retire_after(retirement); // no waits, existing release already complete
#endif
}
void release(const char* why){
    for(int i=0;i<WdOuter::limit;i++)releaseOne(i,why);
}
void fail(int i,const char* why) {
    g_wd_outer.failed=true;
    g_wd_outer.rows[i].shown=0;
    g_cc_note="The game could not draw the extra garment. The original stays on.";
    logf("fabric: unavailable item=%08x (%s)",g_wd_outer.rows[i].extra.h,why);
    release(why);
}
bool intact(const av::View& v) {
    if(!v.source || !v.player.valid() || !exists(v.player) || ped_ptr_by_handle(v.player)!=v.source ||
       !bs_same(entity_guid(v.source),v.player))return false;
    if(g_cc.open)
        return g_subj.on && !g_pe.on && !g_subj.cross && g_subj.ptr==v.source &&
               g_doll.ptr==v.source && g_editor_peds.count(v.source) && bs_same(v.player,g_subj.h);
    return !g_subj.on && v.source==real_player_ptr() && bs_same(v.player,real_player_ped()) &&
           story_model(g_who_played,v.source);
}
bool onlyPiece(const Layer& layer){
    const auto worn=capture(layer.view.copy);
    return worn.size()==1 && worn.front().h==layer.item.h && !wd_state_change(worn.front(),layer.item);
}
// The helper's garment uses the helper's own morph streams and entity
// height. Match the visible wearer, including changes made inside F5.
// Called only after validating the owner, link and single-piece outfit.
void syncFit(Layer& a){
    const auto& v=a.view;
    if(g_bs_sv || g_bs_sq || g_cc_busy || v.model==v.source || !v.linked)return;
    float size=0;
    if(hl_size_of(v.source,size) && std::isfinite(size) &&
       size>=CC_MIN_SIZE-1.001f && size<=CC_MAX_SIZE-.999f)
        frame_set(v.model,size);
    if(!g_shape_ok || g_now<a.nextFit)return;
    a.nextFit=g_now+.20;
    const auto src=store_of(v.source),dst=store_of(v.model);
    if(!src || !dst || src==dst || (g_cc.open && dst==store_of(real_player_ptr())))return;
    const auto from=dofs_of(src),to=dofs_of(dst);
    if(from.empty() || to.empty() || store_of(v.model)!=dst || store_of(v.source)!=src)return;
#ifdef MODMEE_LOCAL_GARMENTS
    const bool row=&a>=layers && &a<layers+WdOuter::limit; // not for the coat of the one who isn't played
    if(row && !distinctStore(a,dst)){mirrors[indexOf(a)].detach();return;}
    auto* shape=row?observe(a,dst,from,to):nullptr;
#endif
    if(a.fitStore!=dst){
        a.fitStore=dst;
        for(auto& c:a.controls)c={};
        a.lastMatched=-1;
    }
    const auto find=[](const auto& list,uint32_t id)->const Dof*{
        for(const auto& d:list)if(d.id==id && d.has && std::isfinite(d.value))return &d;
        return nullptr;
    };
    int matched=0,writes=0,held=0;
    for(size_t k=0;k<std::size(CC_NAMES);++k){
        const auto id=CC_NAMES[k].id;
        const auto* s=find(from,id);
        const auto* d=find(to,id);
        if(!s || !d || s->value<CC_MIN_CTL || s->value>CC_MAX_CTL)continue;
        float target=s->value;
#ifdef MODMEE_LOCAL_GARMENTS
        if(shape){
            const auto& values=shape->current();
            if(auto it=values.find(id);it!=values.end())target+=float(it->second)*.01f;
        }
#endif
        ++matched;
        auto& c=a.controls[k];
        if(std::abs(c.value-target)>.0001f)c={target,0};
        if(std::abs(target-d->value)<=.0001f)continue;
        // Avoid a write loop when the game owns a control.
        if(c.attempts>=3){++held;continue;}
        set_param(dst,id,target);
        ++c.attempts;++writes;
    }
    if(a.lastMatched!=matched || writes)
        logf("fabric: fit %08x target=%s size=%.3f body=%d updated=%d held=%d",a.item.h,
             g_cc.open?"preview":"player",1.f+size,matched,writes,held);
    a.lastMatched=matched;
    if(!writes && matched && !g_cc.open)a.nextFit=g_now+1.;
}
// Account for focus and save stalls BEFORE the editor decides whether a
// pending pick timed out. A long gap may contain no script ticks at all.
struct ActiveClock {
    double last=0;
    bool paused=false;
    void advance(){
        const double gap=last && g_now>last ? g_now-last : 0.;
        last=g_now;
        if(!g_wd_outer.count){paused=false;return;}
        const bool hold=g_bs_sq || g_bs_sv || !imported::gameFront();
        if(hold || paused || gap>.50){

            if(g_wd_outer.until>=g_now-gap)g_wd_outer.until+=gap;
            for(auto& a:layers)if(a.phase!=Idle){
                a.seen+=gap;a.until+=gap;
                if(a.spawn.active)a.spawn.started+=gap;
                if(a.request.st)a.request.at+=gap;
                a.audit=a.checkOwner=0;
                if(!hold)logf("fabric: rechecking %08x after interruption",a.item.h);
            }
        }
        // During a game pause the editor still receives script ticks.
        // Suspend the pose deadline only when BOTH animation streams
        // stopped. Cap recovery for broken bindings. Keep maker expiry.
        else for(int i=0;i<WdOuter::limit;i++){
            auto& a=layers[i];
            if(!a.posing)continue;
            const auto& pose=model_pose::use(i);
            const unsigned samples=pose.captures.load();
            if(samples!=a.samples || pose.count.load()!=a.poses)a.quiet=0;
            else if(a.quiet<120){
                a.quiet+=gap;
                a.until+=gap;
                if(g_wd_outer.until>=g_now-gap && i==0)g_wd_outer.until+=gap;
            }
            a.samples=samples;
        }
        paused=hold;
    }
} clock;
// A live pose says nothing about what the player is wearing. Read the
// player on an ordinary script turn, even when the copy's owner is away.
// Only a real, previously confirmed player layer can yield the outfit.
bool ownerChanged(){
    if(g_cc.open || clock.paused)return false;
    for(auto& a:layers){
        if(a.phase!=Following || g_now<a.checkOwner || !intact(a.view))continue;
        if(bs_q(bsn::IS_ENTITY_DEAD,a.view.player)!=0){
            release("owner unavailable");
            return true;
        }
        const auto worn=capture(a.view.player);
        for(auto& b:layers)if(b.phase==Following && b.view.source==a.view.source){
            b.checkOwner=g_now+.12;
            if(b.view.load!=g_load_over_gen || b.view.lead!=g_cc_who)continue;
            if(contains(worn,b.base.h) && !contains(worn,b.item.h))continue;
            // No kit data can also mean a stream transition. Hide the
            // helper then, but only latch an actual wardrobe read.
            if(!worn.empty() && g_wd_outer.includes(b.item.h)){
                g_wd_yield={b.view.source,b.view.lead,b.view.load};
                g_game_layers.observe(b.view.lead,b.view.source,b.view.load,true);
                logf("fabric: standing down until next clothing choice, native base=%08x extra=%08x",b.base.h,b.item.h);
            }
            release("owner outfit changed");
            return true;
        }
        break;
    }
    return false;
}
// A program can send a one-off task on the same tick as the click.
// Require repeated turns on a specific thread before it owns a new layer.
struct MakerHistory {
    struct Entry { uintptr_t program=0; uint32_t key=0; double last=0; int hits=0; };
    Entry recent[16]{};
    bool ready(uintptr_t program,uint32_t key){
        if(!program || !key)return false;
        auto* oldest=&recent[0];
        for(auto& entry:recent){
            if(entry.program==program && entry.key==key){
                const double elapsed=g_now-entry.last;
                if(elapsed<0 || elapsed>.25)entry.hits=0;
                else if(elapsed<.006)return entry.hits>=3;
                entry.last=g_now;
                if(entry.hits<3)++entry.hits;
                return entry.hits>=3;
            }
            if(entry.last<oldest->last)oldest=&entry;
        }
        *oldest={program,key,g_now,1};
        return false;
    }
} makers;
// V53: the script of this very turn. g_last_prog is only known after some
// copy was made, which never happens while F5 stays closed.
uintptr_t makerProgram(){return g_prog_here?g_prog_here:g_last_prog;}
bool makerSteady(){return makers.ready(makerProgram(),cur_script_key(nullptr));}
bool clock_paused(){return clock.paused;}
#ifdef MODMEE_PRIVATE_COAT_LAYER
// V52, for the log only: how often each check held the coat back since the
// last report. Script turns differ, so one tick alone says little.
struct Holds {
    struct Row { const char* why=nullptr; unsigned n=0; } rows[16]{};
    unsigned calls=0;
    void add(const char* why){
        if(!why||!*why)why="unnamed";
        for(auto& r:rows){
            if(!r.why){r={why,1};return;}
            if(!strcmp(r.why,why)){++r.n;return;}
        }
    }
    std::string text() const {
        std::string out;
        for(const auto& r:rows)if(r.why){
            if(!out.empty())out+=", ";
            out+=std::string(r.why)+"="+std::to_string(r.n);
        }
        return out.empty()?"none":out;
    }
} holds;
const char* idleHold(const Layer& a,bool started){
    if(started)return "other_layer_first";
    if(g_now<a.audit)return "short_pause";
    if(g_bs_sv||g_bs_sq)return "game_saving";
    if(!imported::gameFront())return "game_not_in_front";
    if(g_cc.open?!g_subj.tick:!prog_frequent())return g_prog_can?"script_too_slow":"script_cannot_make_ped";
    if(g_bs_tasks.size()>=6||g_bs_orphans.size()>=30)return "copy_queue_full";
    if(!makerProgram()||!cur_script_key(nullptr))return "script_unknown";
    return "script_not_steady_yet";
}
const char* ownerHold(const av::View& v){
    if(!intact(v))return "player_actor_check";
    if(in_load())return "loading";
    if(bs_ask(bsn::IS_CUTSCENE_PLAYING))return "cutscene";
    if(bs_ask(bsn::IS_SAVE_IN_PROGRESS)||bs_ask(bsn::IS_AUTOSAVE_QUEUED))return "game_saving";
    if(bs_ask(bsn::IS_PLAYER_SWITCH_IN_PROGRESS))return "character_switch";
    if(!imported::allowed())return "editor_or_body";
    return "player_dead";
}
const char* modeHold(const WdOuter& x,bool selected,bool yielded){
    if(!g_stack_clothes)return "mode_layers_off";
    if(x.failed)return "mode_layer_failed";
    if(x.who!=g_cc_who||x.who!=g_who_played)return "mode_character";
    if(x.load!=g_load_over_gen)return "mode_other_load";
    if(!selected)return "mode_selection";
    if(yielded)return "mode_yielded";
    if(in_load())return "loading";
    if(g_game_cut)return "cutscene";
    if(g_subj.on!=g_cc.open)return "mode_preview";
    if(wd_bare_for(g_cc_who))return "mode_undressed";
    if(importSwitch.busy()||av::live())return "mode_import";
    return "mode_editor";
}
#define COAT_HOLD(why) do{if(coat_person::is_coat(x.extra.h)&&!g_cc.open)holds.add(why);}while(0)
#else
#define COAT_HOLD(why) do{}while(0)
#endif
void tickOne(int i,bool& started){
    auto& a=layers[i];
    auto& x=g_wd_outer.rows[i];
    auto& pose=model_pose::use(i);
    if(i>=g_wd_outer.count){releaseOne(i,"layer removed");return;}
    auto& v=a.view;
#ifdef MODMEE_PRIVATE_COAT_LAYER
    // Private V29 diagnostic startup stays dormant in the real player.
    // Genuine stock F5 preview is untouched; normal release handles handoff.
    // Once the exact source has armed, no second or preview child can
    // start before the close-only transaction ends. Unrelated real actors
    // do not acquire this private frozen-owner guard.
    if(f2_coat::frozen_owner() && (g_cc.open||i!=0||x.extra.h!=mgs::private_coat::kItem||!f2_coat::allow_player_coat())){
       releaseOne(i,"private F2 exact owner terminal/other Layer");return;
    }
    if(coat_person::is_coat(x.extra.h) && !g_cc.open && model_pose::fullPhysicsFault.load()){
        releaseOne(i,"full fur helper pose refused; exact original coat rollback required");return;
    }
    if(coat_person::is_coat(x.extra.h) && !g_cc.open && !f2_coat::allow_player_coat()){
       releaseOne(i,"private F2 dormant/retired");return;
    }
    if(coat_person::is_coat(x.extra.h) && (!private_coat_layer_eligible(x.extra) ||
       !wd_find(x.base.h) || !wd_outer_eligible(x.base))) {
        if(a.phase==Idle){const char* why=private_coat_refusal(x.extra);COAT_HOLD(*why?why:"Hazmat_not_usable");}
        releaseOne(i,"private coat identity lost");return;}
#endif
    if(a.phase!=Idle && (a.item!=x.extra || a.base!=x.base || a.depth!=x.depth ||
       v.source!=(g_cc.open?g_subj.ptr:real_player_ptr()))){
        releaseOne(i,"preview or player handoff");
        return;
    }
    if(clock.paused){
        COAT_HOLD(g_bs_sq||g_bs_sv?"game_saving":!imported::gameFront()?"game_not_in_front":"just_resumed");
        return;
    }
    // Animation callbacks already mirror the pose. Between audits, do no
    // native calls or skeleton reads. Never infer ownership from a timer.
    if(a.phase==Following){
        x.shown=v.source;
        if(g_now<a.audit)return;
    }
    if(a.phase!=Idle && !intact(v)){releaseOne(i,"source changed");return;}
    if(a.phase==Idle && i==0 && !g_cc.open && coat_person::is_coat(x.extra.h) && stayAdopt(a,g_wd_outer)){x.shown=a.view.source;return;}
    if(a.phase==Idle){
        // The editor can only run on the stand-in's owning thread. The
        // busiest script may be a different one for the entire visit.
        // spawn_ped still requires a live task token on this exact thread.
        if(started || g_now<a.audit || g_bs_sv || g_bs_sq || !imported::gameFront() ||
           (g_cc.open ? !g_subj.tick : !prog_frequent()) ||
           g_bs_tasks.size()>=6 || g_bs_orphans.size()>=30 ||
           !makers.ready(makerProgram(),cur_script_key(nullptr))){COAT_HOLD(idleHold(a,started));return;}
        a.audit=g_now+.1;
        v.source=g_cc.open?g_subj.ptr:real_player_ptr();
        v.player=g_cc.open?g_subj.h:real_player_ped();
        v.lead=g_cc_who;v.load=g_load_over_gen;
        if(!intact(v) || !imported::allowed() || bs_q(bsn::IS_ENTITY_DEAD,v.player)!=0){COAT_HOLD(ownerHold(v));return;}
        // One program can have several script threads. Bind the whole
        // stack to a single maker so a sibling never depends on a less
        // frequent thread. Skip old actors awaiting preview handoff.
        for(const auto& earlier:layers){
            if(earlier.phase!=Idle && earlier.view.source==v.source &&
               !bs_in_maker(earlier.view.owner,earlier.view.ownerKey))return;
        }
        const auto worn=capture(v.player);
        if(!contains(worn,x.base.h) || contains(worn,x.extra.h)){
            COAT_HOLD(worn.empty()?"outfit_unreadable":contains(worn,x.extra.h)?"coat_worn_directly":"Hazmat_not_worn");return;}
        a.model=v.lead==PERSCHAR_JASON?CC_DOLL_JASON:CC_DOLL_MODEL;
        if(!model_loaded(a.model)){COAT_HOLD("Jason_model_loading");request_model(a.model);return;}
        auto pos=coords_of(v.player);
        if(!std::isfinite(pos.x+pos.y+pos.z)||(!pos.x&&!pos.y)){COAT_HOLD("player_position");return;}
        pos.z-=2.f;
        const auto why=spawn_ped(a.model,pos,0.f,a.spawn);
        if(!why.empty()){
            if(!a.poses++)logf("fabric: waiting %08x (%s)",x.extra.h,why.c_str());
            COAT_HOLD("copy_refused");
            a.audit=g_now+.35;return;
        }
        started=true;a.depth=x.depth;a.item=x.extra;a.base=x.base;a.until=g_now+4.;a.seen=g_now;
        a.phase=Spawning;v.owner=a.spawn.prog;v.ownerKey=a.spawn.key;
        bs_maker_note(v.owner,v.ownerKey);
        logf("fabric: waiting for clothing copy item=%08x target=%s maker=%u",a.item.h,g_cc.open?"preview":"player",v.ownerKey);
        return;
    }
    if(g_now>a.until && a.phase!=Following){
        logf("fabric: timed out %08x phase=%d posing=%d frames=%u",a.item.h,int(a.phase),int(a.posing),pose.count.load()-a.poses);
        fail(i,"load timeout");return;
    }
    if(!bs_in_maker(v.owner,v.ownerKey)){
        // A different thread gets no copy writes. An advancing pose
        // counter for this link is evidence the render callback is live.
        // A lost link with neither script nor poses still expires.
        if(a.phase==Following && a.posing){
            const auto frames=pose.count.load();
            if(frames!=a.observed){
                a.observed=frames;
                a.seen=g_now;
            }
        }
        if(g_now-a.seen>(coat_person::is_coat(a.item.h)&&a.phase!=Following?1.:3.))fail(i,"owner absent during active gameplay");
        return;
    }
    a.seen=g_now;
    if(a.phase==Spawning){
        H h{};
        const int r=spawn_poll(a.spawn,h,10.);
        if(!r)return;
        if(r<0 || !h.valid() || !exists(h) || bs_same(h,real_player_ped()) || bs_same(h,v.player) ||
           entity_model(h)!=a.model){fail(i,"unverified copy");return;}
        const auto dest=ped_ptr_by_handle(h);
        if(!dest || dest==v.source || dest==real_player_ptr() || dest==g_subj.ptr || dest==g_doll.ptr ||
           (g_editor_peds.count(dest) && g_editor_peds.at(dest)<=0) ||
           !bs_same(entity_guid(dest),h)){fail(i,"copy identity");return;}
        v.copy=h;v.model=dest;g_editor_peds[dest]=0;
        bs_vis(h,false);
        ent_call(nat::FREEZE_ENTITY_POSITION,h,1);
        ent_call(nat::SET_ENTITY_INVINCIBLE,h,1);
        ent_call(nat::SET_ENTITY_COMPLETELY_DISABLE_COL,h,0,1);
        bs_col(h,false);
        if(!a.request.ask({a.item},nullptr)){fail(i,"item request refused");return;}
        a.phase=Dress;
        return;
    }
    if(!ours(a)){fail(i,"copy changed");return;}
    if(a.phase==Dress){
        int result=a.request.poll(v.copy);
        if(!result)return;
        if(result<0){fail(i,"dress rejected");return;}
        a.phase=Confirm;a.audit=g_now+.08;
        return;
    }
    if(g_now>=a.audit){
        a.audit=g_now+.20;
        if(!onlyPiece(a)){
            if(a.phase==Following)fail(i,"unexpected copy wardrobe");
            return;
        }
        if(g_cc.open || a.phase!=Following){
            const auto worn=capture(v.player);
            if(!contains(worn,x.base.h)||contains(worn,x.extra.h)||
               bs_q(bsn::IS_ENTITY_DEAD,v.player)!=0){
                releaseOne(i,"owner outfit changed");return;
            }
        }
        if(!imported::allowed()){a.until=g_now+1.;return;}
        if(!a.posing){
            // A freshly loaded core has no local handle to the pose
            // callback until it resolves the shared animation service.
            if(!site_ok(S_SKEL_UPDATE)||!site_ok(S_BONE_ID_TO_IDX)||
               !st_hook_install().empty()){fail(i,"pose service unavailable");return;}
            if(!av::moveCopy(v)||!av::linkCopy(v)){fail(i,"attachment refused");return;}
            v.linked=true;
            st_hook_attach();
            a.poses=pose.count.load();
            a.posing=true;
        }
        if(!av::attached(v)){fail(i,"attachment lost");return;}
        // Let the model publish a verified pose before changing its shape.
        if(a.phase==Following)syncFit(a);
    }
    if(!a.posing)return;
    bool strictCoatRoot=false;
#ifdef MODMEE_PRIVATE_COAT_LAYER
    // Existing exact registered and owned disposable Layer only, never ordinary garments.
    if(coat_person::is_coat(a.item.h) && !g_cc.open){
        // Never fall back to predictive stock alignment on an unverified
        // exact coat. A lost identity follows existing Layer refusal.
        if(a.item.v!=0x44e21c90u || !private_coat_layer_eligible(a.item) ||
           !intact(v) || !ours(a)){fail(i,"private coat root identity changed");return;}
        strictCoatRoot=true;
    }
#endif
    if(!pose.sample(v.source,v.model,x.outer,x.depth,strictCoatRoot)){
        if(a.phase==Following && g_now>=a.until)fail(i,"pose unavailable");
        return;
    }
    const auto now=pose.count.load();
    if(now!=a.poses){
        a.observed=a.poses=now;a.until=g_now+1.;
        if(a.phase==Confirm && onlyPiece(a) && av::attached(v)){
#ifdef MODMEE_PRIVATE_COAT_LAYER
            if(coat_person::is_coat(x.extra.h)) {
                const auto src=store_of(v.source),dst=store_of(v.model);
                if(!private_coat_layer_eligible(x.extra) || !src || !dst || src==dst ||
                   dst==store_of(real_player_ptr()) || !distinctStore(a,dst) || !ours(a)) {
                    fail(i,"private coat copy/store not distinct");return;
                }
            }
#endif
            bs_vis(v.copy,true);
            if(bs_q(bsn::IS_ENTITY_VISIBLE,v.copy)!=1){fail(i,"copy stayed hidden");return;}
            a.phase=Following;x.shown=v.source;syncFit(a);
            if(g_cc.open){g_wd_copy_next=0;g_cc_note="Layer fitted.";}
            logf("fabric: attached %08x over %08x target=%s, one garment, live pose thread=%u",a.item.h,a.base.h,g_cc.open?"preview":"player",v.ownerKey);
        }
    }else if(a.phase==Following && g_now>=a.until)fail(i,"pose interrupted");
}
void tick(){
    auto& x=g_wd_outer;
#ifdef MODMEE_PRIVATE_COAT_LAYER
    ++holds.calls;
#endif
#ifdef MODMEE_LOCAL_GARMENTS
    for(int i=0;i<WdOuter::limit;++i){
        auto& m=mirrors[i];
        if((m.serial||!m.kept.empty())&&(i>=x.count||m.key!=binding(i)||!candidate(i)))m={};
    }
#endif
    const bool selected=g_stack_clothes && x.who==g_cc_who && x.who==g_who_played &&
                        x.load==g_load_over_gen && !x.failed && x.selected(g_wear);
    const bool yielded=selected && g_wd_yield.holds(real_player_ptr(),x.who,x.load) &&
                       !(g_cc.open && (wardrobe_edited(x.who) || su_tryon_on()));
    if(!selected || yielded || g_pe.on || g_wear_cross || in_load() || g_bs_on || g_game_cut ||
       g_bs.st!=BodySwap::Off || g_cc.cmp || importSwitch.busy() || av::live() ||
       g_subj.on!=g_cc.open || g_npc_browse || wd_bare_for(g_cc_who)){
#ifdef MODMEE_PRIVATE_COAT_LAYER
        if(x.includes(mgs::private_coat::kItem)&&!g_cc.open)holds.add(modeHold(x,selected,yielded));
#endif
        release("owner, mode or selection changed");
        if(x.load!=g_load_over_gen || x.who!=g_cc_who)x={};
        return;
    }
    if(ownerChanged())return;
    bool started=false;
    for(int i=0;i<WdOuter::limit && !x.failed;i++)tickOne(i,started);
#ifdef MODMEE_PRIVATE_COAT_LAYER
    private_coat_bridge_refresh();
#endif
}
}
