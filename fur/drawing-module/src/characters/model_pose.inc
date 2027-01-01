// Mirror local rotations from the active lead into the disposable rendered model only.
// The destination uses the FR1 rig. Always resolve each side by bone ID, since
// FR1 and story LODs can reassign slots independently during one animation.
namespace model_pose {
using modmee::motion::Mapping;
using modmee::motion::Motion;
using modmee::motion::capacity;
// V56: shared with the avatar mod, made once and kept until the game closes.
std::atomic<modmee::coat::Wire*> coatWire[2]{}; // Jason's, Lucia's
std::atomic<bool> fullPhysicsFault{false}; // latch for exact private expanded coat, no reset while live
void openSkin(uint64_t life);
struct Link : Mapping {
    int layerKind=-1,depth=1;
    bool add(const StSkel& a,const StSkel& b,const char* name,bool pos=false,float clearance=0,float ease=0,const char* driver=nullptr){
        const auto id=st_bone_id(name);
        int i=un_bone_idx(a.obj,driver?st_bone_id(driver):id),j=un_bone_idx(b.obj,id);
        if(i<0||i>=sc||j<0||j>=dc||count==capacity)return false;
        for(int k=0;k<count;k++)if(joint[k].target==j)return true;
        const int group=modmee::motion::scale_group(name);
        if(layerKind>=0 && layerKind<=5){
            namespace motion=modmee::motion;
            if(group==motion::Arm)ease=.10f;
            if(group==motion::Forearm)ease=.05f;
            if(group==motion::Chest)ease=.06f;
            if(group==motion::Middle)ease=.095f;
            if(!strncmp(name,"skel_",5) && (strstr(name,"spine") || strstr(name,"clavicle") ||
               strstr(name,"upperarm") || strstr(name,"forearm")))pos=true;
        }
        if(garment && ((layerKind>=10 && layerKind<=14) || layerKind==8 || layerKind==9)){
            namespace motion=modmee::motion;
            if(group==motion::Leg || group==motion::Middle)ease=.04f;
            if(group==motion::Calf)ease=.03f;
        }
        if(garment){
            // Fit the first outer piece over the base at full clearance.
            // Every subsequent piece starts from that same moving surface.
            pos=true;
            const float factor=1.f+.48f*(depth-1);
            clearance*=factor;ease*=factor;
        }
        const bool trunk=garment && (!strcmp(name,"skel_root") || !strcmp(name,"skel_pelvis") ||
            !strncmp(name,"skel_spine",10));
        auto& entry=joint[count++];
        entry={i,j,pos,group,clearance,ease,trunk};
        if(garment && !strncmp(name,"skel_",5)){
            namespace motion=modmee::motion;
            if(!strcmp(name,"skel_pelvis"))entry.cloth=motion::Hip;
            else if(!strncmp(name,"skel_spine",10))entry.cloth=motion::Spine;
            else if(strstr(name,"clavicle") || strstr(name,"upperarm") || strstr(name,"forearm") ||
                    strstr(name,"thigh") || strstr(name,"calf"))entry.cloth=motion::Limb;
        }
        return true;
    }
    // V56: exactly the bones the coat's hair hangs on and their parents, with
    // place, turn and size as the body has them. No room for cloth in between.
    bool bindCoat(const StSkel& a,const StSkel& b){
        using namespace modmee::coat;
        static_assert(std::size(bone)<=capacity);
        for(const auto& x:bone){
            const int i=un_bone_idx(a.obj,x.id),j=un_bone_idx(b.obj,x.id);
            if(i!=x.index || j!=x.index || i>=sc || j>=dc){
                logf("private F2 V60: bone %08x is %d on the body and %d on the coat, expected %d",x.id,i,j,x.index);
                return false;
            }
            const bool trunk=&x==bone || x.index==1; // root and pelvis
            joint[count++]={i,j,true,-1,0.f,0.f,trunk,modmee::motion::Skip};
        }
        root=joint[0].target;
        return true;
    }
    bool bind(const StSkel& a,const StSkel& b){
        if(!a.obj||!b.obj||a.obj==b.obj||!a.n||!b.n||a.count>4096||b.count>4096)return false;
        src=a.obj;dst=b.obj;sc=int(a.count);dc=int(b.count);count=0;
        if(!rd(a.obj+0x18,sourcePart)||!rd(b.obj+0x18,part)||!part||!sourcePart)return false;
        if(strictCoatRoot)return bindCoat(a,b);
        if(add(a,b,"skel_root",true) && garment)root=joint[0].target;
        if(!garment && g_cfg.imported_turns)add(a,b,"root",true);  // the bone above it: what turns there turns the whole body
        if(!add(a,b,"skel_pelvis",true)||!add(a,b,"skel_head")||
           !add(a,b,"skel_l_upperarm")||!add(a,b,"skel_r_upperarm")||
           !add(a,b,"skel_l_thigh")||!add(a,b,"skel_r_thigh"))return false;
        for(auto* name:{"skel_spine_root","skel_spine0","skel_spine1","skel_spine2","skel_spine3",
            "skel_spine4","skel_spine5","skel_neck1","skel_neck2","bm_spine_root","bm_spine0",
            "bm_spine1","bm_spine2","bm_spine3","bm_spine4","bm_spine5","bm_neck1","bm_neck2","bm_head"})
            add(a,b,name);
        for(auto* side:{"l","r"}){
            char name[56]{};
            for(auto* group:{"skel","bm"})for(auto* bone:{"clavicle","upperarm","forearm","hand","thigh","calf","foot","toe0","toe1"}){
                snprintf(name,sizeof name,"%s_%s_%s",group,side,bone);add(a,b,name);
            }
            // A finger has four joints, the thumb three. Skin on the last one: only on a character imported with imported_fingers=1.
            const int last=!garment && g_cfg.imported_fingers?4:3;
            if(!garment || layerKind>14)for(int i=0;i<5;i++)for(int j=0;j<last;j++){
                snprintf(name,sizeof name,"skel_%s_finger%d%d",side,i,j);
                add(a,b,name);
            }
        }
        if(garment && layerKind<=7){
            const int original=count;
            // A long top can share the trouser belt and thigh helpers.
            // Keep these with the pelvis even while the torso twists.
            for(const auto& bone:CF_BONES)
                if(!strncmp(bone.name,"gm_l01_c_pelvis_",16) ||
                   !strncmp(bone.name,"gm_l01_c_spine0_",16) ||
                   !strncmp(bone.name,"gm_l01_c_spine1_",16) ||
                   !strncmp(bone.name,"gm_l01_l_thigh01_",17) ||
                   !strncmp(bone.name,"gm_l01_r_thigh01_",17))
                    add(a,b,bone.name,true,bone.grp==1?.033f:bone.grp==2?.024f:0.f);
            for(const char* n:{"skel_spine6","skel_neck0","bm_neck0","rb_l_thigh01","rb_r_thigh01",
                "bm_pelvis","bm_pelvisfront","bm_pelvisrear","bm_cleavage","mh_ribupper","mh_ribmid",
                "mh_riblo","mh_sternum","mh_diaphragm","mh_traprearupper"})
                add(a,b,n);
            // Fit the outer garment to the lead's own moving torso, including
            // body edits. No shared vertex buffers or player scales are edited.
            for(const auto& bone:CF_BONES){
                if(!strncmp(bone.name,"gm_u01_",7)){
                    const float gap=bone.grp==0?.045f:bone.grp==4?.021f:bone.grp==1?.036f:bone.grp==2?.025f:.023f;
                    add(a,b,bone.name,true,gap);
                }else if(!strncmp(bone.name,"gm_bra_",7)){
                    add(a,b,bone.name,true,.019f);
                }else if(!strncmp(bone.name,"bm_stomach",10) || !strcmp(bone.name,"bm_l_breast") || !strcmp(bone.name,"bm_r_breast"))
                    add(a,b,bone.name,true,0,bone.name[3]=='s'?.11f:.055f);
            }
            // Sleeves also use the shoulder rolls, elbow and muscle helpers.
            for(const auto* side:{"l","r"}){
                char name[56]{};
                for(const auto* bone:{"acromion","scapula","collarbone"}){
                    snprintf(name,sizeof name,"skel_%s_%s",side,bone);add(a,b,name);
                }
                for(const auto* bone:{"armpit","deltoidmid","deltoidfront","deltoidback","scapula","trapezius",
                        "deltoid","pectoralis","pectoralislo","top_breast","bot_breast","spine4","spine3","spine2","spine1","spine0"}){
                    snprintf(name,sizeof name,"bm_%s_%s",side,bone);add(a,b,name,true,0,.05f);
                }
                for(const auto* bone:{"armpit","humerushead","teres","collarbone","pec","pecupper","latissimus"}){
                    snprintf(name,sizeof name,"mh_%s_%s",side,bone);add(a,b,name);
                }
                for(const auto* ring:{"upperarm01","upperarm02","elbow","forearm01","forearm02"})
                    for(const auto* region:{"o","i","cf","cb"}){
                        snprintf(name,sizeof name,"gm_u01_%s_%s_%s",side,ring,region);
                        const float gap=ring[0]=='u'?.014f:.009f;
                        if(add(a,b,name,true,gap))continue;
                        const int j=un_bone_idx(b.obj,st_bone_id(name));
                        if(j>=0 && j<dc && sleeves.size<int(std::size(sleeves.bone)))
                            sleeves.bone[sleeves.size++]={j,gap*(1.f+.48f*(depth-1))};
                    }
                for(const auto* bone:{"shoulder01","shoulder02","shoulder03","wrist01","wrist02","wrist03"}){
                    snprintf(name,sizeof name,"rb_%s_%s",side,bone);add(a,b,name);
                }
                for(const auto* bone:{"upperarmlo","bicep","bicepdefinition","tricep","deltoiddefinition","brachioradialis"}){
                    snprintf(name,sizeof name,"bm_%s_%s",side,bone);add(a,b,name,true,0,.06f);
                }
                for(const auto* bone:{"bicep","bicepbulge","triceplower","forearmupper","outerelbow","innerelbow","elbowupper","elbowlower","elbowcrease"}){
                    snprintf(name,sizeof name,"mh_%s_%s",side,bone);add(a,b,name);
                }
            }
            // A loose hem uses a separate surface ring. Resolve each
            // side independently. A bare lead need not have that ring.
            for(const auto* ring:{"c_pelvis","c_spine0","c_spine1","l_thigh01","r_thigh01","c_thigh01"})
                for(const auto* side:{"cf","cb","l","r","lb","rb","lf","rf","o"}){
                    const bool thigh=strstr(ring,"thigh")!=nullptr;
                    if(thigh && strcmp(side,"cf") && strcmp(side,"cb") && (ring[0]=='c'||strcmp(side,"o")))continue;
                    if(!thigh && !strcmp(side,"o"))continue;
                    char name[56]{};
                    snprintf(name,sizeof name,"gm_srfl_%s_%s",ring,side);
                    const float gap=thigh?.012f:strstr(ring,"pelvis")?.022f:.030f;
                    // SRFL and U01 use the same parent and axes for
                    // these 32 ring points. An independent cloth pose
                    // on the copy otherwise twists the hem away.
                    char driver[56]{};
                    snprintf(driver,sizeof driver,"gm_u01_%s_%s",ring,side);
                    if(!add(a,b,name,true,gap,0,driver))add(a,b,name,true,gap);
                }
            logf("fabric: upper fit %d matched helpers and %d sleeve points for category %d",count-original,sleeves.size,layerKind);
        }else if(garment && layerKind<=14){
            for(const auto& bone:CF_BONES){
                if(!strncmp(bone.name,"gm_l01_",7))add(a,b,bone.name,true,.010f);
                else if(bone.field>=0 && (strstr(bone.name,"butt")||strstr(bone.name,"stomach")))add(a,b,bone.name,true,0,.04f);
            }
        }
        return count>=16;
    }
};
// Extra look-ahead of the private coat in thousandths of a step. V55 finds
// the right step per frame, so this stays 0 unless a test asks for more.
std::atomic<int> coatLead{0};
int parseLead(const char* text){
    char* end=nullptr;const double v=std::strtod(text,&end);
    return end==text || !std::isfinite(v) || v<0. || v>200. ? -1 : int(v*10.+.5);
}
std::atomic<int> coatHold{2},coatNear{40}; // frames; centimetres
std::atomic<unsigned> foldedPoses{0};
int numberIn(const char* name,double top,double scale){ // -1 = no such file or no such number
    char path[512]{};
    const DWORD n=GetEnvironmentVariableA("USERPROFILE",path,260);
    if(!n || n>=260)return -1;
    strcat_s(path,"\\Documents\\Codex\\2026-12-14\\add-a-streamable-http-mcp-server\\work\\next221\\roadmap\\fur-v60\\");strcat_s(path,name);
    const HANDLE f=CreateFileA(path,GENERIC_READ,FILE_SHARE_READ|FILE_SHARE_WRITE|FILE_SHARE_DELETE,nullptr,OPEN_EXISTING,0,nullptr);
    if(f==INVALID_HANDLE_VALUE)return -1;
    char text[32]{};DWORD got=0;
    const bool ok=ReadFile(f,text,sizeof text-1,&got,nullptr)!=0;
    CloseHandle(f);
    const int v=ok?parseLead(text):-1; // tenths, 0 to 200
    return v<0 || v>top*10?-1:int(v*scale/10+.5);
}
void readLead(uint64_t now){ // script thread, once a second
    static uint64_t next=0;
    if(now<next)return;
    next=now+1000;
    int v=numberIn("coat_lead.txt",200,10);
    if(v>=0 && coatLead.exchange(v)!=v)logf("private F2 V60: coat look-ahead set to %d.%d percent",v/10,v%10);
    v=numberIn("coat_hold.txt",modmee::coat::holdMax,1);
    if(v>=0 && coatHold.exchange(v)!=v)logf("private F2 V60: ears and tail held back %d frames",v);
    v=numberIn("coat_near.txt",150,1);
    if(v>=0 && coatNear.exchange(v)!=v)logf("private F2 V60: coat away below %d cm from the camera",v);
}
struct Channel {
// Whose coat this channel moves, and whether that one isn't played just now. Both only change while no coat is on it, or without a new wearer.
std::atomic<int> person{0};std::atomic<bool> staying{false},ownFault{false},coatAway{false},headAway{false}; // all of it; only head and neck (first person)
float cameraGap=-1;modmee::coat::Fold fold;modmee::coat::HeadFold headFold;
modmee::coat::Wire* wire() const {return coatWire[person.load()].load();}
std::atomic<bool>& fault(){return staying.load()?ownFault:fullPhysicsFault;}
uint64_t skinAge() const {const auto* w=wire();const uint64_t at=w?w->word[5].load():0,now=private_ms();return !w||w->word[6].load()!=wearer.load()?~0ull:now>at?now-at:0;}
// A source callback only reads its own skeleton. Publish a complete pose,
// then release the mailbox before updating the copy. The game can dispatch
// source and copy concurrently. Never wait for another animation job.
std::atomic_flag lock=ATOMIC_FLAG_INIT, rendering=ATOMIC_FLAG_INIT;
std::atomic<uintptr_t> active{0},watch{0};
std::atomic<unsigned> count{0},faults{0},captures{0},repeats{0},fallbacks{0};
std::atomic<unsigned> generation{0};
Motion frame,endpoint;          // accessed only under rendering
Motion coatPrior;bool coatPriorOk=false; // the sample before endpoint, same lock
std::atomic<unsigned> coatSame{0},coatOld{0},coatLive{0},coatGuess{0},coatJoints{0};
unsigned heldFrames=0,halfIntervals=0;
std::atomic<unsigned> interpolated{0};
std::atomic<unsigned> aligned{0};
modmee::motion::Travel travel;     // under lock
unsigned travelGen=~0u;
modmee::motion::CoatTravel coatTravel; // under lock
std::atomic<int> advance{0};
std::atomic<int64_t> validUntil{0};
std::atomic<unsigned> led{0};
std::atomic<unsigned> coatFresh{0},coatHeld{0},coatNoLive{0},coatAge{0},coatTooHeld{0},coatRejected{0};
modmee::motion::ClothOutput cloth;
std::atomic<uintptr_t> clothOwner{0};
std::atomic<unsigned> clothed{0},clothSeen{0},clothFaults{0};
Motion published;               // accessed only under lock
int64_t clothSampleAt=0;
Link links,callbackLinks;        // script thread, mailbox respectively
unsigned frameGen=0,serial=0,lastSerial=0;
std::atomic<uintptr_t> fittedSource{0};
// V56. Body and coat are posed by two jobs of the same frame, in any order.
// If the coat's comes first it waits a moment for the body's, instead of
// guessing. Bounded: at most coatPatience, and only while the body is alive.
std::atomic<int64_t> bodyAt{0},bodyStep{0};      // microseconds
std::atomic<uint64_t> wearer{0};
std::atomic<unsigned> waits{0},waitedOut{0},waitedUs{0},dressed{0},undressed{0};
static constexpr int64_t coatPatience=2500;
xil::fur_multi::Pose fullPose; xil::fur_multi::Driver fullDriver; unsigned fullValidGen=~0u; uint64_t fullWaitFrom=0;
modmee::coat::Breeze breeze;                   // the same
modmee::coat::Carry carry;                     // under lock, as the next two
modmee::coat::Skin posedSkin=modmee::coat::rest(),frameSkin=modmee::coat::rest(); // of `published`, of `endpoint`
bool posed=false,framePosed=false;
std::atomic<uintptr_t> carried{0};             // the skeleton that has our ear bones in it
std::atomic<unsigned> carries{0},carryMisses{0},givenBack{0};
static int64_t micros(){
    using namespace std::chrono;
    return duration_cast<microseconds>(steady_clock::now().time_since_epoch()).count();
}
static bool bodyMissing(int64_t now,int64_t at,int64_t step){
    return at>0 && step>0 && now-at>step/2 && now-at<3*step+20000;
}
void bodyPosed(){
    const auto now=micros(),was=bodyAt.load();
    const auto d=now-was;
    if(was && d<4000)return;                      // the same frame once more
    if(was && d<200000)bodyStep.store(d);
    bodyAt.store(now);
}
void awaitBody(){
    const auto from=micros(),at=bodyAt.load();
    if(!bodyMissing(from,at,bodyStep.load()))return;
    ++waits;
    auto now=from;
    while(bodyAt.load()==at && now-from<coatPatience){
        for(int i=0;i<40;++i)YieldProcessor();
        now=micros();
    }
    if(bodyAt.load()==at)++waitedOut;
    waitedUs+=unsigned(now-from);
}
bool take(){                                      // the mailbox, held only for a copy
    for(int i=0;i<20000;++i){if(!lock.test_and_set())return true;YieldProcessor();}
    return false;
}
void stop(){askSkin(0);bodyAt.store(0);bodyStep.store(0);fittedSource.store(0);watch.store(0);active.store(0);++generation;advance.store(0);validUntil.store(0);clothOwner.store(0);}
void askSkin(uint64_t who){ // only the coat's own channel ever asks
    modmee::coat::Use tables(person.load());
    const auto had=wearer.exchange(who);
    if(auto* w=wire())if(who || had){if(who)modmee::coat::sayWants(*w);w->word[modmee::coat::holdWord].store(uint64_t(coatHold.load())+1);w->word[modmee::coat::words-1].store(who);}
    if(!who){coatAway.store(false);headAway.store(false);if(had)if(auto* w=wire())w->word[modmee::coat::carriedWord].store(0);}
}
// Only the current skeleton's own callback reads its matrix. A recycled
// pointer, changed binding or incomplete snapshot leaves the local pose alone.
bool placement(uintptr_t obj,uintptr_t expected,modmee::motion::Placement& out){
    if(expected<0x10000 || (expected&3))return false;
    auto slot=reinterpret_cast<const volatile uintptr_t*>(obj+8);
    if(*slot!=expected)return false;
    std::memcpy(out.m,reinterpret_cast<const void*>(expected),sizeof out.m);
    if(*slot==expected)return true;
    out={};return false;
}
bool captureSource(uintptr_t obj){
    if(!obj||watch.load()!=obj||callbackLinks.src!=obj||active.load()!=callbackLinks.dst||
       *reinterpret_cast<uintptr_t*>(obj+0x18)!=callbackLinks.sourcePart)return false;
    const auto buf=*reinterpret_cast<uintptr_t*>(obj);
    const int n=*reinterpret_cast<int*>(obj+0x1D8);
    const int bones=*reinterpret_cast<int*>(obj+0x1D4);
    if(buf<0x10000||(buf&15)||n<1||n>2048||bones<1||bones>4096||bones!=callbackLinks.sc)return false;
    const auto* map=reinterpret_cast<const int16_t*>(buf+size_t(2*n+1)*48);
    Motion next;
    if(!next.sample(callbackLinks,map,n,reinterpret_cast<const float*>(buf)))return false;
    if(next.rootSample>=0 && callbackLinks.ownerMatrix){
        const auto gen=generation.load();
        if(travelGen!=gen){travel={};coatTravel={};travelGen=gen;}
        const bool placed=placement(obj,callbackLinks.ownerMatrix,next.origin);
        const auto now=modmee::motion::Stride::millis();
        if(next.strictCoatRoot){
            if(placed && next.origin.valid())next.rootCapturedAt=now;
            next.coatStep=coatTravel.sample(next.origin,now);
        }else next.stride=travel.sample(next.origin,now);
    }
    if(next.garment)clothSampleAt=modmee::motion::Stride::millis();
    published=next;++serial;++captures;
    if(next.strictCoatRoot)bodyPosed();
    return true;
}
// In the body's own pose job, right after `captureSource`, under lock: the bones
// that carry the ear skin. Drawn with this very pose, like the coat's hairs.
void carryEars(uintptr_t obj){
    posed=false;
    if(!published.strictCoatRoot)return;
    auto* w=wire();
    const auto skin=w?modmee::coat::read(*w,wearer.load(),private_ms()):modmee::coat::rest();
    if(!skin.ask){giveBack(obj);return;}
    const auto buf=reinterpret_cast<float*>(*reinterpret_cast<uintptr_t*>(obj));
    const int n=*reinterpret_cast<int*>(obj+0x1D8),count=*reinterpret_cast<int*>(obj+0x1D4); // checked by captureSource
    const auto* map=reinterpret_cast<const int16_t*>(reinterpret_cast<uintptr_t>(buf)+size_t(2*n+1)*48);
    const auto update=reinterpret_cast<void (*)(uintptr_t)>(g_base+S_SKEL_UPDATE.rva);
    if(carried.load()!=obj)carry.on=false;        // another skeleton: what we kept isn't its own
    update(obj);
    const bool ok=carry.dress(buf,map,n,count,skin);
    update(obj);
    carried.store(ok?obj:0);
    if(!ok){++carryMisses;return;}
    ++carries;posedSkin=skin;posed=true;
    w->word[modmee::coat::carriedWord].store(private_ms());
}
void giveBack(uintptr_t obj){ // under lock, in this skeleton's own pose job
    if(!obj || carried.load()!=obj)return;
    carried.store(0);
    const auto buf=*reinterpret_cast<uintptr_t*>(obj);
    const int n=*reinterpret_cast<int*>(obj+0x1D8);
    if(!carry.on || buf<0x10000 || (buf&15) || n<1 || n>2048)return;
    carry.back(reinterpret_cast<float*>(buf),n);
    reinterpret_cast<void (*)(uintptr_t)>(g_base+S_SKEL_UPDATE.rva)(obj);
    ++givenBack;
}
// The coat went: this skeleton isn't watched any more but still has our bones.
void leftover(uintptr_t obj){
    if(carried.load()!=obj || watch.load()==obj || !take())return;
    __try {
        __try {giveBack(obj);}
        __except(EXCEPTION_EXECUTE_HANDLER){carried.store(0);++faults;}
    } __finally {lock.clear();}
}
bool consume(uintptr_t obj){
    const unsigned gen=generation.load();
    if(!obj||active.load()!=obj)return false;
    bool fresh=false,consecutive=false;
    if(endpoint.strictCoatRoot?take():!lock.test_and_set()){
        if(published.dst==obj && (gen!=frameGen||serial!=lastSerial)){
            consecutive=gen==frameGen && serial==lastSerial+1 && endpoint.dst==obj;
            if(published.strictCoatRoot){coatPriorOk=consecutive;if(consecutive)coatPrior=endpoint;}
            endpoint=published;framePosed=posed;frameSkin=posedSkin;frameGen=gen;lastSerial=serial;fresh=true;
        }
        lock.clear();
    }
    if(!fresh){
        ++repeats;
        if(heldFrames<3)++heldFrames;
        frame=endpoint;
    }else{
        // With a hidden driver, the game sometimes supplies every second
        // pose. Require repeated evidence before adding one frame of delay.
        if(consecutive && heldFrames==1)halfIntervals=std::min(3u,halfIntervals+1);
        else halfIntervals=0;
        heldFrames=0;
        if(halfIntervals>=2 && !endpoint.garment){
            Motion mid;
            if(mid.between(frame,endpoint)){frame=mid;++interpolated;}
            else frame=endpoint;
        }else frame=endpoint;
    }
    return frameGen==gen&&frame.dst==obj&&gen==generation.load()&&active.load()==obj;
}
modmee::motion::Baseline state[4096]{};
unsigned appliedGen=~0u;
bool run(uintptr_t obj){
    if(!obj||obj!=active.load()||obj!=frame.dst||*reinterpret_cast<uintptr_t*>(obj+0x18)!=frame.part)return false;
    auto buf=*reinterpret_cast<uintptr_t*>(obj);
    int n=*reinterpret_cast<int*>(obj+0x1D8);
    int bones=*reinterpret_cast<int*>(obj+0x1D4);
    if(buf<0x10000||(buf&15)||n<=0||n>2048||bones!=frame.dc)return false;
    const auto* map=reinterpret_cast<const int16_t*>(buf+size_t(2*n+1)*48);
    // Only the visual model receives adjustments, after the verified pose.
    // The script thread publishes the rig values as one atomic snapshot.
    if(appliedGen!=frameGen){
        for(auto& s:state)s.slot=-1;
        appliedGen=frameGen;
    }
    if(frame.strictCoatRoot && frame.rootCapturedAt>0){
        const int old=frame.coatStep.behind(modmee::motion::Stride::millis()-frame.rootCapturedAt);
        if(old){++coatOld;if(coatPriorOk && frame.continueFrom(coatPrior,float(std::min(old,1))))++coatJoints;}
        else ++coatSame;
    }
    const int coatRoot=frame.strictCoatRoot && bones>0?map[modmee::coat::bone[0].index]:-1;
    if(coatRoot>=0 && coatRoot<n)fold.before(reinterpret_cast<float*>(buf)+12*coatRoot);
    if(frame.strictCoatRoot)headFold.before(reinterpret_cast<float*>(buf),n);
    xil::fur_multi::Lease fullLease{};
    bool fullIds=false;
    if(frame.strictCoatRoot){
        fullIds=true;
        for(const auto& e:xil::fur_multi::actual_helpers){if(!xil::fur_multi::live_helpers)break;
            if(un_bone_idx(obj,e.source.id)!=e.source.index || un_bone_idx(obj,e.helper.id)!=e.helper.index){fullIds=false;break;}
        }
        fullLease={obj,wearer.load(),uint64_t(frameGen)+1,uint64_t(lastSerial)+1,uint64_t(lastSerial)+1,
            reinterpret_cast<float*>(buf),map,n,bones,true,true,fullIds,false,false,!coatAway.load()};
        fullPose.before(fullLease);
    }
    if(!frame.apply(reinterpret_cast<float*>(buf),map,n,bones,state)){
        if(frame.strictCoatRoot){
            fullDriver.clear();fault().store(true);
            if(coatRoot>=0&&coatRoot<n){fold.after(reinterpret_cast<float*>(buf)+12*coatRoot);reinterpret_cast<void (*)(uintptr_t)>(g_base+S_SKEL_UPDATE.rva)(obj);++foldedPoses;}
        }
        return false;
    }
    if(frame.strictCoatRoot){
        using modmee::motion::CoatRootGate;
        const auto now=modmee::motion::Stride::millis();
        const auto gate=modmee::motion::coat_root_gate(frame.rootCapturedAt,now,heldFrames);
        if(gate==CoatRootGate::NoLiveSource)++coatNoLive;
        else if(gate==CoatRootGate::TooOld)++coatAge;
        else if(gate==CoatRootGate::TooManyHeld)++coatTooHeld;
        else {
            modmee::motion::Placement copy,live;
            const bool old=frame.coatStep.behind(now-frame.rootCapturedAt)>0;
            // The body's matrix of this very frame. Same checks as its own
            // callback: still the watched skeleton, still that matrix.
            const auto body=watch.load();
            const bool known=old && body && body==callbackLinks.src && callbackLinks.dst==obj &&
                             placement(body,callbackLinks.ownerMatrix,live) && frame.moved(live);
            if(old){if(known)++coatLive;else ++coatGuess;}
            if(placement(obj,frame.copyMatrix,copy) &&
               frame.followCoat(reinterpret_cast<float*>(buf),map,n,copy,now,heldFrames,coatLead.load()*.001f,known?&live:nullptr)==CoatRootGate::Aligned){
                ++aligned;if(heldFrames)++coatHeld;else ++coatFresh;
            }else ++coatRejected; // includes intentionally no-op equal poses
        }
    }else if(frame.garment && frame.rootSample>=0 && !heldFrames){
        modmee::motion::Placement copy;
        if(placement(obj,frame.copyMatrix,copy)){
            const auto now=modmee::motion::Stride::millis();
            const bool leading=now<validUntil.load() && frame.stride.offset(frame.origin,advance.load()*.001f,now);
            if(frame.follow(reinterpret_cast<float*>(buf),map,n,copy)){
                ++aligned;if(leading)++led;
            }
        }
    }
    if(!frame.garment && bones<=4096)frame.shape(reinterpret_cast<float*>(buf),map,n,state,modmee::motion::adjustment.load());
    const auto update=reinterpret_cast<void (*)(uintptr_t)>(g_base+S_SKEL_UPDATE.rva);
    update(obj);
    if(frame.strictCoatRoot){
        const auto* w=wire();
        auto skin=w?modmee::coat::read(*w,wearer.load(),private_ms()):modmee::coat::rest();
        const auto liveAge=skin.age;
        if(liveAge<0&&framePosed&&frameSkin.age>=0)skin=frameSkin; // paused: what the body wore in this very pose
        if(framePosed)modmee::coat::share(skin,frameSkin);
        breeze.begin((framePosed?frameSkin:skin).wind,frame.origin.valid()?frame.origin.m:nullptr,private_ms(),liveAge<0);
        if(modmee::coat::dress(reinterpret_cast<float*>(buf),map,n,bones,skin,&breeze))update(obj);
        if(modmee::coat::tipCount){static unsigned said=0;if(said++%900==0&&said<900*80){logf("fur coat: moving fur: %d patches, live %d, air %.2f, wet %.2f, pushed up to %.1f mm",int(modmee::coat::tipCount),int(breeze.live),breeze.power,breeze.wet,breeze.most*1000);breeze.most=0;}}
        // Expanded coat has weighted helpers even when wind is disabled.
        // Never reveal on a failing clone check. Original garment creation
        // reveals only after run() success increments pose count.
        const auto failFull=[&](){
            fullPose.before(fullLease);fullDriver.clear();fault().store(true);
            if(coatRoot>=0 && coatRoot<n){fold.after(reinterpret_cast<float*>(buf)+12*coatRoot);update(obj);++foldedPoses;}
            return false;
        };
        if(fault().load()||coatRoot<0||coatRoot>=n)return failFull();
        const uint64_t nowFull=private_ms();
        const auto fullSource=xil::fur_multi::source_state(liveAge,frame.rootCapturedAt>0?uint64_t(frame.rootCapturedAt):0,nowFull,fullValidGen==frameGen);
        const bool fullHeld=fullSource==xil::fur_multi::Source::Held;
        static float fullLast[28][3]{};static uint64_t fullHeldFrom=0;static unsigned fullHolds=0;
        if(fullSource==xil::fur_multi::Source::Wait){
            if(!fullWaitFrom)fullWaitFrom=nowFull;
            static unsigned fullWaitSaid=0;
            if(nowFull-fullWaitFrom>1500&&fullWaitSaid<10){++fullWaitSaid;logf("XIL FULL FUR: still waiting for the body's data, fur folded");fullWaitFrom=nowFull;}
            fullDriver.clear();
            fold.after(reinterpret_cast<float*>(buf)+12*coatRoot);update(obj);++foldedPoses;return false;
        }
        fullLease.source_current=true;
        fullWaitFrom=0;
        if(fullHeld&&!fullHeldFrom)fullHeldFrom=nowFull;
        if(!fullHeld&&fullHeldFrom){if(++fullHolds<=40)logf("XIL FULL FUR: held its last pose for %.1f s while the body stood still, goes on (#%u)",(nowFull-fullHeldFrom)*.001,fullHolds);fullHeldFrom=0;}
        if(!framePosed||!fullLease.visible)fullDriver.clear();
        float offsets[28][3]{};
        if(fullHeld){fullDriver.clear();std::memcpy(offsets,fullLast,sizeof offsets);fullLease.physics_enabled=framePosed&&fullLease.visible;}
        else {
            fullLease.physics_enabled=framePosed&&fullLease.visible&&xil::fur_multi::live_helpers&&fullDriver.offsets(frameSkin,frame.origin,fullLease,nowFull,offsets);
            if(fullLease.physics_enabled)std::memcpy(fullLast,offsets,sizeof fullLast);else std::memset(fullLast,0,sizeof fullLast);
        }
        if(!fullLease.physics_enabled&&!fullLease.visible)fullDriver.clear();
        const auto fullResult=fullPose.after(fullLease,xil::fur_multi::actual_helpers,xil::fur_multi::live_helpers,offsets);
        if(fullResult==xil::fur_multi::Status::RefuseAndFallback||fullResult==xil::fur_multi::Status::NoPoseRequired){
            {logf("XIL FULL FUR: refused: %s, helper %d (bone %d for %d), places %d %d %d of %d, %d bones; hidden until the game is closed",fullPose.why,fullPose.whyAt,
                fullPose.whyAt<0?-1:xil::fur_multi::actual_helpers[fullPose.whyAt].helper.index,fullPose.whyAt<0?-1:xil::fur_multi::actual_helpers[fullPose.whyAt].source.index,fullPose.whyA,fullPose.whyB,fullPose.whyC,n,bones);
             char row[700];int at=0;
             for(const auto& e:xil::fur_multi::actual_helpers){if(!xil::fur_multi::live_helpers)break;const int h=xil::fur_multi::slot(fullLease,e.helper.index);if(at<640)at+=snprintf(row+at,sizeof row-at," %d:%d%s",e.helper.index,h,h>=0&&xil::fur_multi::independent(fullLease,e.helper.index,h)?"":"!");}
             logf("XIL FULL FUR: places of the tip bones (! = shared or none):%s",row);
             at=0;row[0]=0;
             for(int b=0;b<bones&&at<640;++b){const int h=xil::fur_multi::slot(fullLease,b);if(h>=0&&xil::fur_multi::independent(fullLease,b,h))at+=snprintf(row+at,sizeof row-at," %d",b);}
             logf("XIL FULL FUR: bones with a place of their own:%s",row);
             return failFull();}
        }
        update(obj);
        const float fullOff=fullPose.real_error(fullLease,xil::fur_multi::actual_helpers,xil::fur_multi::live_helpers);
        static int fullBad=0;static float fullMost=0;fullBad=fullOff>xil::fur_multi::tip_error_fatal?fullBad+1:0;fullMost=std::max(fullMost,fullOff);
        if(fullOff<0||fullBad>=20){
            logf("XIL FULL FUR: after the update the tips are %.1f mm off (planned %.1f mm, helper %d); hidden until the game is closed",fullOff*1000,fullPose.worst*1000,fullPose.worstAt);return failFull();
        }
        fullValidGen=frameGen;static unsigned fullSaid=0;
        if(fullSaid++%600==0){logf("XIL FULL FUR: moving=%d, tips off at most %.1f mm (planned %.1f mm at helper %d), pushed up to %.1f mm",int(fullLease.physics_enabled),fullMost*1000,fullPose.worst*1000,fullPose.worstAt,fullDriver.most*1000);fullMost=0;fullPose.worst=0;fullDriver.most=0;}
        if(skin.age>=0)++dressed;else ++undressed;
        if(coatAway.load() && coatRoot>=0 && coatRoot<n){
            fold.after(reinterpret_cast<float*>(buf)+12*coatRoot);update(obj);++foldedPoses;
        }else if(headAway.load() && !staying.load() && headFold.after(reinterpret_cast<float*>(buf),map,n,bones,skin))update(obj);
    }
    return true;
}
// The same clock as the avatar mod's.
static uint64_t private_ms(){return uint64_t(modmee::motion::Stride::millis());}
// The garment source is sampled after the usual body and clothing
// adjustments. Imported models keep the original capture order.
void transfer(uintptr_t obj){
    if(!obj)return;
    modmee::coat::Use tables(person.load());
    transferNow(obj);
}
void transferNow(uintptr_t obj){
    if(obj==watch.load()){
        if(wearer.load()?!take():lock.test_and_set())return;
        __try {
            __try {if(captureSource(obj))carryEars(obj);}
            __except(EXCEPTION_EXECUTE_HANDLER){stop();++faults;}
        } __finally {lock.clear();}
        return;
    }
    if(obj!=active.load())return;
    if(wearer.load())awaitBody();
    if(obj!=active.load()||rendering.test_and_set())return;
    __try {
        __try { if(consume(obj)&&run(obj))++count;else {++faults;if(endpoint.strictCoatRoot&&fullValidGen==frameGen)fault().store(true);} }
        __except(EXCEPTION_EXECUTE_HANDLER) {if(endpoint.strictCoatRoot)fault().store(true);stop();++faults;}
    } __finally {rendering.clear();}
}
void pose(uintptr_t obj){if(obj!=fittedSource.load())transfer(obj);}
void afterFit(uintptr_t obj){if(obj==fittedSource.load())transfer(obj);}
// Existing animation callbacks only. Resolve offsets in the live pose job,
// then consume a fresh pose on a verified outgoing clothing frame.
void observeCloth(uintptr_t job,uintptr_t obj){
    if(!obj || active.load()!=obj || published.dst!=obj || !published.garment ||
       callbackLinks.dst!=obj || watch.load()!=callbackLinks.src ||
       *reinterpret_cast<const uintptr_t*>(obj+0x18)!=published.part)return;
    const auto owner=*reinterpret_cast<const uintptr_t*>(job+0x40);
    const auto map=*reinterpret_cast<const uintptr_t*>(job+0x38);
    const auto work=*reinterpret_cast<const uintptr_t*>(job+0x28);
    if(owner<0x10000 || map<0x10000 || work<0x10000 || (work&15))return;
    cloth.pose(generation.load(),obj,owner,map,work,published,modmee::motion::Stride::millis(),
        [work,map](int bone,size_t bytes){
            const auto* q=hl_frame_q(work,map,bone,bytes);
            return q?uintptr_t(q)-work:~size_t(0);
        });
    ++clothSeen;
    clothOwner.store(owner);
}
void applyCloth(uintptr_t job,uintptr_t owner){
    if(!owner || owner!=clothOwner.load() || active.load()!=published.dst ||
       !watch.load() || watch.load()!=callbackLinks.src || callbackLinks.dst!=published.dst ||
       !*reinterpret_cast<const uint8_t*>(job+0x40))return;
    const auto to=*reinterpret_cast<const uintptr_t*>(job+0x28);
    const auto from=*reinterpret_cast<const uintptr_t*>(job+0x30);
    const auto bytes=*reinterpret_cast<const uint32_t*>(job+0x50);
    const auto now=modmee::motion::Stride::millis();
    if(now<clothSampleAt || now-clothSampleAt>120){cloth={};return;}
    if(cloth.copy(generation.load(),owner,to,from,bytes,published,now))++clothed;
}
void clothEvent(uintptr_t job,uintptr_t id,bool posePass){
    if(clothFaults.load() || lock.test_and_set())return;
    __try{
        __try{
            if(posePass)observeCloth(job,id);
            else applyCloth(job,id);
        }__except(EXCEPTION_EXECUTE_HANDLER){clothOwner.store(0);++clothFaults;}
    }__finally{lock.clear();}
}
unsigned seen=0;
modmee::motion::Lag lag; // script thread only
uint64_t measureAt=0;
void measure(const StSkel& a,const StSkel& b,uint64_t tick){
    if(links.strictCoatRoot){advance.store(0);validUntil.store(0);return;}
    if(!links.ownerMatrix || tick<measureAt || !site_ok(S_SKEL_WORLD_POS))return;
    measureAt=tick+120;
    if(lock.test_and_set())return;
    const auto stride=published.stride;
    lock.clear();
    const auto now=modmee::motion::Stride::millis();
    if(!stride.current(now)){
        lag={};advance.store(0);validUntil.store(0);return;
    }
    // Compare the finished pelvis positions once per wardrobe audit.
    // A stale bind or a changed LOD cannot supply a correction.
    const auto id=st_bone_id("skel_pelvis");
    const int i=un_bone_idx(a.obj,id),j=un_bone_idx(b.obj,id);
    StV4 p{},q{};
    int16_t src=-1,dst=-1;
    if(i<0 || j<0 || unsigned(i)>=a.count || unsigned(j)>=b.count ||
       !rd(a.slot_tab()+2*i,src) || !rd(b.slot_tab()+2*j,dst) || src<0 || dst<0 || src>=a.n || dst>=b.n ||
       !st_world_pos(a.obj,i,p) || !st_world_pos(b.obj,j,q)){
        lag={};advance.store(0);validUntil.store(0);return;
    }
    advance.store(lag.observe(stride,p.x-q.x,p.y-q.y,p.z-q.z,now));
    validUntil.store(now+520);
}
uint64_t lastCapture=0;
unsigned audits=0;
uint64_t nextAudit=0;
// Sample the actual world-space alignment after animation and attachment.
// Script thread only. After three samples, limit the checks to one
// reading every five seconds, for a maximum of two minutes per link.
void audit(const StSkel& a,const StSkel& b,uint64_t now){
    if(audits>=(links.ownerMatrix?26u:3u) || now<nextAudit || !site_ok(S_SKEL_WORLD_POS))return;
    ++audits;nextAudit=now+(audits<3?1800:5000);
    std::string result;
    for(const char* name:{"skel_pelvis","skel_spine4","skel_l_upperarm","skel_r_upperarm",
            "bm_stomach","bm_l_breast","gm_u01_c_spine4_cf","gm_u01_c_spine0_cf","gm_u01_l_delt_o",
            "skel_spine0","gm_u01_c_pelvis_cf","gm_u01_c_spine1_cf","gm_l01_c_pelvis_cf","gm_srfl_c_spine1_cf"}){
        const auto id=st_bone_id(name);
        const int i=un_bone_idx(a.obj,!strcmp(name,"gm_srfl_c_spine1_cf")?st_bone_id("gm_u01_c_spine1_cf"):id),j=un_bone_idx(b.obj,id);
        StV4 p{},q{};
        char s[80]{};
        int16_t src=-1,dst=-1;
        if(i>=0 && j>=0 && unsigned(i)<a.count && unsigned(j)<b.count &&
           rd(a.slot_tab()+2*i,src) && rd(b.slot_tab()+2*j,dst) && src>=0 && dst>=0 && src<a.n && dst<b.n &&
           st_world_pos(a.obj,i,p) && st_world_pos(b.obj,j,q) &&
           std::isfinite(p.x+p.y+p.z+q.x+q.y+q.z))
            snprintf(s,sizeof s," %.0f,%.0f,%.0f",1000*(q.x-p.x),1000*(q.y-p.y),1000*(q.z-p.z));
        else snprintf(s,sizeof s," -");
        result+=s;
    }
    logf("fabric: joints mm layer=%d tick=%u poses=%u source=%u aligned=%u held=%u faults=%u%s lead=%d adjusted=%u cloth=%u/%u errors=%u",
         links.layerKind,audits,count.load(),captures.load(),aligned.load(),repeats.load(),faults.load(),result.c_str(),advance.load(),led.load(),
         clothed.load(),clothSeen.load(),clothFaults.load());
    if(links.strictCoatRoot)logf("private V29 root-follow: fresh=%u held=%u no-live=%u age=%u too-held=%u no-op/rejected=%u lead=%d max-age-ms=110 same-frame=%u older=%u (body known=%u predicted=%u joints=%u)",
        coatFresh.load(),coatHeld.load(),coatNoLive.load(),coatAge.load(),coatTooHeld.load(),coatRejected.load(),coatLead.load(),coatSame.load(),coatOld.load(),coatLive.load(),coatGuess.load(),coatJoints.load());
}
// Once a second: is the coat ahead of (+) or behind (-) the body, along its
// own direction of travel? Same reading as the joints line.
uint64_t nextCoatAudit=0;
unsigned coatAudits=0;
void coatAudit(const StSkel& a,const StSkel& b,uint64_t now){
    if(now<nextCoatAudit || coatAudits>=1200 || !site_ok(S_SKEL_WORLD_POS))return;
    nextCoatAudit=now+1000;
    const auto id=st_bone_id("skel_pelvis");
    const int i=un_bone_idx(a.obj,id),j=un_bone_idx(b.obj,id);
    StV4 p{},q{};
    if(i<0 || j<0 || unsigned(i)>=a.count || unsigned(j)>=b.count || !st_world_pos(a.obj,i,p) || !st_world_pos(b.obj,j,q))return;
    if(lock.test_and_set())return;
    const auto s=published.coatStep;
    lock.clear();
    const float dx=q.x-p.x,dy=q.y-p.y,dz=q.z-p.z,d=std::sqrt(s.x*s.x+s.y*s.y);
    if(!std::isfinite(dx+dy+dz+d) || !s.ok || d<.01f)return; // only while moving
    ++coatAudits;
    logf("private F2 V60: coat offset along=%+.0f across=%+.0f up=%+.0f mm, step=%.0f mm turn=%.1f deg lead=%d",
         1000*(dx*s.x+dy*s.y)/d,1000*(dx*s.y-dy*s.x)/d,1000*dz,1000*d,s.yaw*57.29578f,coatLead.load());
}
// Script thread, every tick: is the camera inside the body? The game fades the body then, not the coat.
void cameraLook(const StSkel& a){
    static float body[(2*2048+1)*12];
    static int16_t map[4096];
    vise::NativeCall c{};
    float m[16];
    if(a.n<1 || a.n>2048 || a.count>4096 || !a.emtx || !safe_read(a.buf,body,size_t(2*a.n+1)*48) || !safe_read(a.slot_tab(),map,size_t(a.count)*2) ||
       !safe_read(a.emtx,m,sizeof m) || !call(0x13D4BE90ACAD1FDAULL,c)){coatAway.store(false);headAway.store(false);cameraGap=-1;return;} // GET_FINAL_RENDERED_CAM_COORD
    const vise::Vec3 v=c.return_vec3();
    const float cam[3]={v.x,v.y,v.z};
    const auto at=coords_of(real_player_ped()); // `sample` lets only the player through here
    if(!modmee::coat::stand(m,at.x,at.y,at.z)){coatAway.store(false);headAway.store(false);cameraGap=-1;return;}
    const float last=cameraGap;
    cameraGap=modmee::coat::nearest(body,map,a.n,int(a.count),m,cam);
    const float head=modmee::coat::headGap(body,map,a.n,int(a.count),m,cam);
    const bool inside=coatNear.load()>0 && modmee::coat::inHead(headAway.load(),head);
    if(inside!=headAway.load()){
        headAway.store(inside);static unsigned told=0;
        if(told++<200)logf("fur coat: first person: %s, camera %.2f m from the head",inside?"fur of head and neck away, the rest stays":"fur of head and neck back",head);
    }
    if(inside){coatAway.store(false);return;}
    const bool was=coatAway.load(),is=modmee::coat::away(was,was || last<0?cameraGap:modmee::coat::ahead(last,cameraGap,coatNear.load()*.01f),coatNear.load()*.01f);
    if(is!=was){coatAway.store(is);static unsigned said=0;if(said++<200)logf("private F2 V60: coat %s, camera %.2f m from the body",is?"away":"back",cameraGap);}
}
// Every two seconds: how far is the coat from the skin, bone by bone?
uint64_t nextFitAudit=0;
unsigned fitAudits=0;
unsigned tipLate[28]{},tipLooks=0;float tipMost[28]{};
void fitAudit(const StSkel& a,const StSkel& b,uint64_t now){
    if(now<nextFitAudit || fitAudits>=1800 || coatAway.load() || headAway.load())return;
    nextFitAudit=now+2000;
    static float body[(2*2048+1)*12],coat[(2*2048+1)*12];
    static int16_t bodyMap[4096],coatMap[4096];
    uintptr_t x=0,y=0;
    if(!safe_read(a.buf,body,size_t(2*a.n+1)*48) || !safe_read(b.buf,coat,size_t(2*b.n+1)*48) ||
       !safe_read(a.slot_tab(),bodyMap,size_t(a.count)*2) || !safe_read(b.slot_tab(),coatMap,size_t(b.count)*2) ||
       !rd(a.obj,x) || !rd(b.obj,y) || x!=a.buf || y!=b.buf)return;
    const auto* w=wire();
    const auto skin=w?modmee::coat::read(*w,wearer.load(),private_ms()):modmee::coat::rest();
    const auto f=modmee::coat::compare(body,bodyMap,a.n,int(a.count),coat,coatMap,b.n,int(b.count),skin);
    ++fitAudits;
    // The tip bones too, at a moment of its own: does something else move them after we set them?
    {++tipLooks;const float none[3]{};
     auto get=[&](int bone,modmee::coat::Xf& t){const int s=bone>=0&&bone<int(b.count)?coatMap[bone]:-1;return s>=0&&s<b.n&&modmee::coat::load(coat+12*(b.n+1+s),t);};
     for(int i=0;i<xil::fur_multi::live_helpers;++i){const auto& e=xil::fur_multi::actual_helpers[i];modmee::coat::Xf s,h;if(!get(e.source.index,s)||!get(e.helper.index,h))continue;
      const float off=xil::fur_multi::tip_error(e,xil::fur_multi::reach[i],s,h,none);tipMost[i]=std::max(tipMost[i],off);if(off>.008f)++tipLate[i];}
     if(tipLooks%15==0){char row[600];int at=0;row[0]=0;for(int i=0;i<xil::fur_multi::live_helpers&&at<560;++i)if(tipLate[i])at+=snprintf(row+at,sizeof row-at," %d for %d: %u times, up to %.0f mm;",xil::fur_multi::actual_helpers[i].helper.index,xil::fur_multi::actual_helpers[i].source.index,tipLate[i],tipMost[i]*1000);
      logf("XIL FULL FUR: tip bones looked at %u times, away from their body part:%s",tipLooks,at?row:" none");}}
    const float ear=modmee::coat::ears(body,bodyMap,a.n,int(a.count),coat,coatMap,b.n,int(b.count),skin);
    logf(staying.load()?"fur coat, not played: fit worst=%.1f mm (part %d) mean=%.2f mm of %d missing=%d":"private F2 V60: coat fit worst=%.1f mm (part %d) mean=%.2f mm of %d missing=%d breath=%.2f face=%.2f, skin bones=%d moving=%d age=%lld ms, waits=%u gave-up=%u mean-wait=%u us step=%lld us dressed=%u undressed=%u hold=%d camera=%.2f m folded=%u, ears on-bones=%d apart=%.1f mm posed=%u missed=%u given-back=%u%s",
         f.worst,f.at,f.mean,f.compared,f.missing,skin.share[35],*std::max_element(skin.share,skin.share+35),skin.known,skin.turns,static_cast<long long>(skin.age),waits.load(),waitedOut.load(),
         waits.load()?waitedUs.load()/waits.load():0u,static_cast<long long>(bodyStep.load()),dressed.load(),undressed.load(),coatHold.load(),cameraGap,foldedPoses.load(),int(skin.on),ear,carries.load(),carryMisses.load(),givenBack.load(),modmee::coat::earsRow);
}
bool sample(uintptr_t source,uintptr_t model,int layerKind=-1,int depth=1,bool strictCoatRoot=false){
    const bool wardrobe=layerKind>=0;
    if(!staying.load() && !active.load())person.store(coat_person::who);
    modmee::coat::Use tables(person.load());
    StSkel a{},b{};
    const bool preview=wardrobe && g_cc.open && g_subj.on && !g_subj.cross && !g_pe.on &&
                       source==g_subj.ptr && g_editor_peds.count(source) && g_editor_peds.count(model);
    if(!source||!model||model==source||model==real_player_ptr()||(!preview && !staying.load() && source!=real_player_ptr())||
       !st_open(source,a)||!st_open(model,b)||a.obj==b.obj||a.buf==b.buf)return false;
    uintptr_t s=0,d=0,buf=0;
    if(!rd(a.obj+0x18,s)||!rd(b.obj+0x18,d))return false;

    const bool follow=wardrobe && a.emtx && b.emtx && a.emtx!=b.emtx;
    const uintptr_t ownerMatrix=follow?a.emtx:0,copyMatrix=follow?b.emtx:0;
    if(links.garment!=wardrobe || links.strictCoatRoot!=strictCoatRoot || links.layerKind!=layerKind || links.depth!=depth || links.src!=a.obj||links.dst!=b.obj||links.sourcePart!=s||links.part!=d||
       links.ownerMatrix!=ownerMatrix || links.copyMatrix!=copyMatrix ||
       links.sc!=int(a.count)||links.dc!=int(b.count)){
        stop();
        Link next;
        next.garment=wardrobe;next.strictCoatRoot=wardrobe&&strictCoatRoot;next.layerKind=layerKind;next.depth=depth;
        if(!next.bind(a,b))return false;
        next.ownerMatrix=ownerMatrix;next.copyMatrix=copyMatrix;
        links=next;
        logf("MODEL joints=%d player=%u model=%u",links.count,a.count,b.count);
    }
    // Seed once or if the game suppresses callbacks on a hidden player.
    // Never replace a new animation sample with an older script-tick copy.
    const auto now=GetTickCount64();
    const unsigned before=captures.load();
    const bool bound=active.load()==b.obj&&watch.load()==a.obj;
    if(wardrobe){
        if(!bound){
            audits=0;nextAudit=now+700;measureAt=0;lag={};
            coatFresh=0;coatHeld=0;coatNoLive=0;coatAge=0;coatTooHeld=0;coatRejected=0;
            coatSame=0;coatOld=0;coatLive=0;coatGuess=0;coatJoints=0;
            // Reuse only the already registered copy and pose services.
            // A missing service leaves the ordinary skeleton path intact.
            if(hl_jh_find(g_hl_jh[0]) && hl_jh_find(g_hl_jh[1]))hl_jh_ready();
        }
        else {measure(a,b,now);audit(a,b,now);if(strictCoatRoot){readLead(now);if(staying.load()){coatAway.store(false);headAway.store(false);}else cameraLook(a);coatAudit(a,b,now);fitAudit(a,b,now);}}
    }
    if(bound){
        if(seen!=before){seen=before;lastCapture=now;}
        if(now-lastCapture<120)return true;
    }
    static int16_t map[4096];
    static float local[2048*12];
    int slots=0;
    if(!safe_read(a.slot_tab(),map,size_t(a.count)*2)||!safe_read(a.buf,local,size_t(a.n)*48)||
       !rd(a.obj,buf)||buf!=a.buf||!rd(a.obj+0x1D8,slots)||slots!=a.n)return false;
    Motion next;
    if(!next.sample(links,map,a.n,local))return false;
    if(next.rootSample>=0 && ownerMatrix && !safe_read(ownerMatrix,next.origin.m,sizeof next.origin.m))
        next.origin={};
    if(lock.test_and_set())return active.load()==b.obj;
    if(!bound||before==captures.load()){
        if(!bound){callbackLinks=links;lastCapture=now;seen=before;cloth={};clothSampleAt=0;}
        else ++fallbacks;
        published=next;++serial;
        fittedSource.store(wardrobe?a.obj:0);active.store(b.obj);watch.store(a.obj);
    }
    askSkin(links.strictCoatRoot?source:0);
    lock.clear();
    return true;
}
};
// Two more than there are layers: for coats that stay on the character who isn't played.
Channel body,clothes[WdOuter::limit+2];
int channelOf[WdOuter::limit];
const bool channelsNamed=[]{for(int i=0;i<WdOuter::limit;++i)channelOf[i]=i;return true;}();
Channel& use(int i){return clothes[channelOf[i]];}
// A channel nothing uses: best one whose last wearer got its bones back.
int spare(int notThis,int norThis){
    int any=-1;
    for(int i=0;i<WdOuter::limit+2;++i){
        bool taken=i==notThis||i==norThis||clothes[i].active.load();
        for(int k:channelOf)if(k==i)taken=true;
        if(taken)continue;
        clothes[i].ownFault.store(false);
        if(!clothes[i].carried.load())return i;
        any=i;
    }
    return any;
}
void clothPose(uintptr_t job){
    uintptr_t skel=0;
    for(auto& c:clothes){
        const auto active=c.active.load(std::memory_order_relaxed);
        if(!active)continue;
        if(!skel)skel=*reinterpret_cast<const uintptr_t*>(job+0x30);
        if(active==skel){c.clothEvent(job,skel,true);return;}
    }
}
void clothCopy(uintptr_t job){
    uintptr_t owner=0;
    for(auto& c:clothes){
        const auto id=c.clothOwner.load(std::memory_order_relaxed);
        if(!id)continue;
        if(!owner)owner=*reinterpret_cast<const uintptr_t*>(job+0x58);
        if(owner==id){c.clothEvent(job,owner,false);return;}
    }
}
auto& count=body.count;
auto& faults=body.faults;
auto& interpolated=body.interpolated;
auto& captures=body.captures;
auto& repeats=body.repeats;
auto& fallbacks=body.fallbacks;
void stop(){body.stop();}
bool sample(uintptr_t source,uintptr_t model){return body.sample(source,model);}
void pose(uintptr_t obj){
    body.pose(obj);
    for(auto& c:clothes)if(c.active.load(std::memory_order_relaxed)==obj)c.pose(obj);
}
void afterFit(uintptr_t obj){
    for(auto& c:clothes)if(c.carried.load(std::memory_order_relaxed)==obj)c.leftover(obj);
    for(auto& c:clothes)if(c.fittedSource.load(std::memory_order_relaxed)==obj)c.afterFit(obj);
}
void openSkin(uint64_t life){
    if(!life)return;
    static constexpr const wchar_t* line[2]{L"StandInPrivateCoatSkinV1",L"StandInPrivateCoatSkinV1L"};
    static constexpr const wchar_t* env[2]{L"MODMEE_PRIVATE_COAT_SKIN_V1",L"MODMEE_PRIVATE_COAT_SKIN_V1L"};
    for(int i=0;i<2;++i){
        if(coatWire[i].load())continue;
        wchar_t name[96]{};
        if(swprintf_s(name,L"Local\\%s_%08X_%016llX",line[i],static_cast<unsigned>(GetCurrentProcessId()),static_cast<unsigned long long>(life))<0)continue;
        const HANDLE h=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,DWORD(sizeof(modmee::coat::Wire)),name);
        if(!h)continue;
        void* v=GetLastError()==ERROR_ALREADY_EXISTS?nullptr:MapViewOfFile(h,FILE_MAP_WRITE,0,0,sizeof(modmee::coat::Wire));
        if(!v || !SetEnvironmentVariableW(env[i],name)){if(v)UnmapViewOfFile(v);CloseHandle(h);continue;}
        coatWire[i].store(new(v) modmee::coat::Wire); // a pose job may read it at any time: never taken away
    }
}
}
