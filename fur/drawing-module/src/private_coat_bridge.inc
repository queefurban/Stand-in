// SPDX-License-Identifier: GPL-3.0-or-later
// Private same-process, read-only service. It publishes identity evidence on the
// existing Modmee layer owner tick only. No new hook, actor mutation, callback
// into game state or arbitrary target resolver.
namespace private_coat_bridge {
using namespace mgs::private_coat_mailbox;
using mgs::private_coat::kItem;
using mgs::private_coat::kDonor;
using mgs::private_coat::kPicture;
constexpr wchar_t kEnv[]=L"MODMEE_PRIVATE_COAT_V1";
constexpr std::array<uint64_t,4> kReceipt={
    0x956d63d1d2d9b800ull,0x2b7a47302907102cull,0x3df8998ff2596028ull,0x272efd5487554e56ull};
static std::mutex lock;
static HANDLE mapping=nullptr;
static Mailbox* mailbox=nullptr;
static uint64_t life=0, last=0;
static std::wstring map_name;
uint64_t monotonic_ms(){
    LARGE_INTEGER c{},f{};
    if(!QueryPerformanceCounter(&c)||!QueryPerformanceFrequency(&f)||c.QuadPart<=0||f.QuadPart<=0||
       uint64_t(f.QuadPart)>UINT64_MAX/1000)return 0;
    const uint64_t a=uint64_t(c.QuadPart),b=uint64_t(f.QuadPart);
    return (a/b)*1000+(a%b)*1000/b;
}
void clear_locked(){
    if(mailbox && mailbox->word[5].load())commit(*mailbox,empty(life));
    last=0;
}
}
void private_coat_bridge_invalidate(){
    private_coat_retire_invalidate();
    std::lock_guard<std::mutex> hold(private_coat_bridge::lock);
    private_coat_bridge::clear_locked();
}
void private_coat_use(int who){
    coat_person::use(who==1);private_coat_quick::coat={mgs::private_coat::kItem,0x44e21c90u};private_coat_quick::anchor={mgs::private_coat::kAnchor,0x44e21c90u};
}
// Once a start of the game: whose coat is here? Before any other part of the coat reads a table.
void private_coat_person(){
    static std::once_flag once;std::call_once(once,[]{
    std::error_code ec;const auto in=imp::kit_dir()/L"ingame";
    const bool j=std::filesystem::exists(in/L"standin-fur-jason"/L"coat.sif",ec),l=std::filesystem::exists(in/L"standin-fur-lucia"/L"coat.sif",ec);
    coat_person::here=int(j)|int(l)<<1;private_coat_use(l&&!j);
    if(j||l)logf("fur coat: here for %s",j&&l?"Jason and Lucia":l?"Lucia":"Jason");
    });
}
void private_coat_bridge_begin(){
    using namespace private_coat_bridge;
    using namespace mgs::private_coat_mailbox;
    std::lock_guard<std::mutex> hold(lock);
    if(mailbox || !mgs::private_coat::kRuntimeApproved)return;
    private_coat_person();
    LARGE_INTEGER counter{};if(!QueryPerformanceCounter(&counter)||counter.QuadPart<=0)return;
    const uint64_t new_life=uint64_t(counter.QuadPart);
    wchar_t name[96]{};
    if(swprintf_s(name,L"Local\\StandInPrivateCoatV1_%08X_%016llX",static_cast<unsigned>(GetCurrentProcessId()),
                   static_cast<unsigned long long>(new_life))<0)return;
    HANDLE h=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,DWORD(kBytes),name);
    if(!h)return;
    const DWORD created=GetLastError();
    if(created==ERROR_ALREADY_EXISTS){CloseHandle(h);return;}
    void* ptr=MapViewOfFile(h,FILE_MAP_WRITE,0,0,kBytes);
    if(!ptr){CloseHandle(h);return;}
    auto* table=new(ptr) Mailbox;
    if(!commit(*table,empty(new_life))||!SetEnvironmentVariableW(kEnv,name)){
        UnmapViewOfFile(ptr);CloseHandle(h);return;
    }
    mapping=h;mailbox=table;life=new_life;map_name=name;last=0;
    private_coat_retire_begin_map(new_life);
    f2_coat::begin_map(new_life);
    // No valid row until the existing layer owner publishes one verified copy.
}
void private_coat_bridge_leave(){
    f2_coat::leave_map();
    private_coat_retire_leave_map();
    using namespace private_coat_bridge;
    using namespace mgs::private_coat_mailbox;
    std::lock_guard<std::mutex> hold(lock);
    if(!mailbox)return;
    commit(*mailbox,empty(0)); // readers holding a read-only view see revocation
    wchar_t current[96]{};
    const DWORD n=GetEnvironmentVariableW(kEnv,current,DWORD(std::size(current)));
    if(n && n<std::size(current) && map_name==current)SetEnvironmentVariableW(kEnv,nullptr);
    UnmapViewOfFile(mailbox);CloseHandle(mapping);
    mailbox=nullptr;mapping=nullptr;life=last=0;map_name.clear();
}
void private_coat_bridge_refresh(){
    private_coat_retire_poll_ack();
    using namespace private_coat_bridge;
    using namespace mgs::private_coat_mailbox;
    using namespace garment_visual;
    const uint64_t now=monotonic_ms();
    uint64_t captured_life=0;
    {
        std::lock_guard<std::mutex> hold(lock);
        if(!mailbox || !life)return;
        captured_life=life;
        if(!now){clear_locked();return;}
    }
    if(g_cc.open || g_subj.on || g_pe.on || g_wear_cross || in_load() ||
       g_game_cut || !g_cfg.look_service || !g_cfg.additem || !g_stack_clothes ||
       g_who_played!=coat_person::key() || g_cc_who!=coat_person::key()){
        private_coat_bridge_invalidate();return;
    }
    int found=-1;
    for(int i=0;i<g_wd_outer.count;++i)if(g_wd_outer.rows[i].extra.h==kItem){
        if(found!=-1){private_coat_bridge_invalidate();return;}found=i;
    }
    if(found<0){private_coat_bridge_invalidate();return;}
    const auto& a=layers[found];const auto& v=a.view;const auto& row=g_wd_outer.rows[found];
    if(a.phase!=Following || !a.posing || !v.linked || row.shown!=v.source ||
       a.item!=row.extra || a.base!=row.base || g_wd_outer.failed ||
       g_wd_outer.load!=g_load_over_gen || v.load!=g_load_over_gen ||
       v.lead!=coat_person::key() || !v.ownerKey || !v.owner ||
       !g_wd_outer.selected(g_wear) || !wd_find(row.base.h)){
        private_coat_bridge_invalidate();return;
    }
    // No new game reads on a different script. Readers reject expired rows.
    if(!bs_in_maker(v.owner,v.ownerKey))return;
    {
        std::lock_guard<std::mutex> hold(lock);
        if(!mailbox || life!=captured_life)return;
        if(last && now>=last && now-last<100)return;
    }
    if(!intact(v) || !ours(a) || !av::attached(v) || !onlyPiece(a) ||
       v.source!=real_player_ptr() || !bs_same(v.player,real_player_ped()) ||
       !private_coat_layer_eligible(a.item) || !wd_outer_eligible(row.base) ||
       bs_q(bsn::IS_ENTITY_VISIBLE,v.copy)!=1 || g_now>=a.until){
        private_coat_bridge_invalidate();return;
    }
    const auto original=capture(v.player),child=capture(v.copy);
    if(std::count(original.begin(),original.end(),row.base)!=1 || contains(original,kItem) ||
       child.size()!=1 || child.front()!=a.item){
        private_coat_bridge_invalidate();return;
    }
    const auto src=store_of(v.source),dst=store_of(v.model);
    const auto pose=model_pose::use(found).count.load();
    if(!src || !dst || src==dst || !distinctStore(a,dst) || !pose ||
       store_of(v.source)!=src || store_of(v.model)!=dst ||
       !coat_person::body(entity_model(v.player),g_lucia_model) || !coat_person::body(entity_model(v.copy),g_lucia_model)){
        private_coat_bridge_invalidate();return;
    }
    const auto* added=ai::added(kItem);
    if(!added || added->coat_load!=g_load_over_gen || added->held.size()!=3 || added->files.size()!=3){
        private_coat_bridge_invalidate();return;
    }
    Snapshot snap=empty(captured_life);
    snap[5]=kValid;snap[6]=now;snap[7]=g_load_over_gen;snap[8]=added->coat_load;
    snap[9]=pack(added->kit,added->v);snap[10]=added->donor;snap[11]=added->picture;
    for(size_t k=0;k<4;++k)snap[12+k]=kReceipt[k];
    snap[16]=v.player.lo;snap[17]=v.player.hi;snap[18]=v.copy.lo;snap[19]=v.copy.hi;
    snap[20]=v.source;snap[21]=v.model;snap[22]=src;snap[23]=dst;
    constexpr const char* order[]={"+hi","","+lo"};
    for(size_t k=0;k<3;++k) {
        const auto wanted=added->held.front().base+order[k];
        auto it=std::find_if(added->files.begin(),added->files.end(),[&](const ai::Added::F& f){return f.stem==wanted;});
        uint32_t handle=0;uint8_t rsc=0;
        if(it==added->files.end() || !ai::slot_get(it->str,&handle,&rsc) || handle!=it->m.raw || rsc!=it->m.rsc){
            private_coat_bridge_invalidate();return;
        }
        snap[24+k]=pack(it->str,handle);snap[27]|=uint64_t(rsc)<<k;
    }
    snap[28]=kJason;snap[29]=kJason;snap[30]=pack(row.base.h,row.base.v);
    snap[31]=pack(uint32_t(pose),v.ownerKey);
    // Re-check owner and current stores after the exact outfit and stream reads.
    if(!intact(v)||!ours(a)||v.load!=g_load_over_gen||store_of(v.source)!=src||store_of(v.model)!=dst){
        private_coat_bridge_invalidate();return;
    }
    snap[0]=2; // structural validation only; commit substitutes real sequence
    if(!well_formed(snap,captured_life,now,kItem,kDonor,kPicture,kReceipt)){
        private_coat_bridge_invalidate();return;
    }
    Snapshot published{};bool got=false;
    {
        std::lock_guard<std::mutex> hold(lock);
        if(mailbox && life==captured_life && commit(*mailbox,snap)){
            last=now;got=read_stable(*mailbox,published);
        }
    }
    if(got)private_coat_retire_publish(published);
}

bool private_coat_bridge_available(){
    std::lock_guard<std::mutex> hold(private_coat_bridge::lock);
    return private_coat_bridge::mailbox && private_coat_bridge::life;
}
