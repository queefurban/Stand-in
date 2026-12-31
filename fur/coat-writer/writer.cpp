// SPDX-License-Identifier: GPL-3.0-or-later
// Private NONINSTALLABLE ordinary-skin experimental multi-root pair compiler.
// No plugin, runtime activation, external process, or game path.
#include "garment_studio/gs_pipeline.hpp"
#include "private_shared_picture.hpp"
#include <iostream>
#include <set>
#include <map>
using namespace mgs;
namespace kit=mgs::kit; namespace zdd=mgs::zdd;
static float angle(V3 a,V3 b){return std::acos(std::clamp(dot(unit(a),unit(b)),-1.f,1.f))*180.f/3.14159265358979323846f;}
static std::vector<V3> quantize(const Fitted& f){const Box b=box_of(f.pos.begin(),f.pos.end());const auto Q=zdd::fit_quantiser({zdd::model_to_slots(sub(b.lo,V3{1e-5f,1e-5f,1e-5f}),1),zdd::model_to_slots(add(b.hi,V3{1e-5f,1e-5f,1e-5f}),1)});std::vector<V3> p;for(auto v:f.pos)p.push_back(zdd::slots_to_model(zdd::decode_position(zdd::encode_position(zdd::model_to_slots(v,1),Q),Q.base,Q.step),1));return p;}
using Row=std::array<int,3>;
static Row spatial(V3 p){return {int(std::llround(double(p[0])*10000)),int(std::llround(double(p[1])*10000)),int(std::llround(double(p[2])*10000))};}
static std::pair<Fitted,kit::AuthoredMultiPairContract> restore(const Fitted& original,const src::Source& raw,const body::Body& body,size_t roots,const fs::path& receipt){
 if(!body.real||body.sex!=1||raw.parts.size()!=1||raw.bones.empty()||raw.bones.size()>64)fail("strict actual Jason source/reference body");
 const auto& p=raw.parts[0];const size_t n=original.pos.size();
 if(n!=roots*3||p.pos.size()!=n||p.nrm.size()!=n||p.uv.size()!=n||p.idx.size()!=roots*6||p.joints.size()!=n||p.weights.size()!=n||original.idx.size()!=p.idx.size())fail("source/fitted dimensions changed (possible UV paint splitting)");
 std::map<Row,uint32_t> lookup;for(uint32_t j=0;j<n;++j)if(!lookup.emplace(spatial(original.pos[j]),j).second)fail("fitted spatial 0.1mm key collision");
 std::vector<uint32_t> tofit(n,UINT32_MAX);std::vector<uint8_t> used(n,0);std::vector<float> recognized(n,0);std::vector<uint8_t> fallback(n,0);
 float pmax=0,nmax=0,uvmax=0,wmax=0;
 kit::AuthoredMultiPairContract c;c.sex=1;c.allowed_palette=body.known;c.expected_joints.resize(n);c.expected_weights.resize(n);if(!std::is_sorted(c.allowed_palette.begin(),c.allowed_palette.end()))fail("actual body known not ordered");
 // Independent explicit documented exact source name/twin/ancestor mapping. No open/fallback body weighting.
 std::vector<uint32_t> native(raw.bones.size(),0);std::vector<std::string> mapping(raw.bones.size());
 auto has=[&](const std::string& n){uint32_t h=joaat(n);return std::binary_search(body.known.begin(),body.known.end(),h)?h:0u;};
 for(size_t i=0;i<raw.bones.size();++i){for(int at=int(i),guard=0;at>=0&&size_t(at)<raw.bones.size()&&guard<64&&!native[i];at=raw.bones[size_t(at)].parent,++guard){
    std::string name=finished::game_name(raw.bones[size_t(at)].name);uint32_t h=has(name);std::string how=at==int(i)?"direct":"ancestor";
    if(!h&&name.rfind("skel_",0)==0){name="bm_"+name.substr(5);h=has(name);how+="_twin";}
    else if(!h&&name.rfind("bm_",0)==0){name="skel_"+name.substr(3);h=has(name);how+="_twin";}
    if(h){native[i]=h;mapping[i]=name+" "+how;}
 }}
 std::vector<double> source_share(raw.bones.size(),0);
 for(uint32_t i=0;i<n;++i){V3 a=fit::to_clothing(p.pos[i]),nn=fit::to_clothing(p.nrm[i]);auto k=spatial(a);float best=1e30;uint32_t at=UINT32_MAX;size_t count=0;
    for(int x=-1;x<=1;++x)for(int y=-1;y<=1;++y)for(int z=-1;z<=1;++z){auto it=lookup.find({k[0]+x,k[1]+y,k[2]+z});if(it==lookup.end())continue;
       float d=len(sub(a,original.pos[it->second]));if(d<=1e-6f){++count;if(d<best){best=d;at=it->second;}}}
    if(count!=1||at==UINT32_MAX||used[at]++)fail("unique exact source -> fitted point bijection");
    pmax=std::max(pmax,best);nmax=std::max(nmax,len(sub(nn,original.nrm[at])));for(int h=0;h<2;++h)uvmax=std::max(uvmax,std::fabs(p.uv[i][h]-original.uv[at][h]));
    tofit[i]=at;
    std::map<uint32_t,float> sum;float source_sum=0,found=0;size_t active=0;
    for(size_t h=0;h<p.weights[i].size();++h){
       float w=p.weights[i][h];if(!std::isfinite(w)||w<0)fail("source invalid weight");if(!w)continue;
       size_t j=p.joints[i][h];if(j>=native.size())fail("source bone index invalid");++active;source_sum+=w;source_share[j]+=w;
       if(native[j]){sum[native[j]]+=w;found+=w;}
    }
    if(!active||active>4||std::fabs(source_sum-1.f)>2e-6f)fail("source ordinary top4 not normalized");
    recognized[at]=found/source_sum;
    if(found<.5f*source_sum){
       // Exact public finished pipeline's documented official body-share fallback.
       // Never synthesize a role bone. Validate actual official fit row before averaging two buried base corners later.
       fallback[at]=1;float total=0;size_t m=0;std::set<uint32_t> seen;
       for(size_t h=0;h<body::INFLUENCES;++h){float w=original.weight[at][h];auto j=original.joint[at][h];if(!std::isfinite(w)||w<0)fail("official fallback invalid weight");
          total+=w;if(w>0){++m;if(!std::binary_search(body.known.begin(),body.known.end(),j)||!seen.insert(j).second)fail("official fallback invalid actual role palette");}}
       if(!m||std::fabs(total-1.f)>2e-6f)fail("official fallback not normalized");
    }else{
       std::vector<std::pair<uint32_t,float>> weights(sum.begin(),sum.end());std::sort(weights.begin(),weights.end(),[](auto&x,auto&y){return x.second!=y.second?x.second>y.second:x.first<y.first;});
       if(weights.size()>4)fail("source mapping >4 expected");
       float total=0;for(auto x:weights)total+=x.second;
       for(size_t h=0;h<weights.size();++h){c.expected_joints[at][h]=weights[h].first;c.expected_weights[at][h]=weights[h].second/total;if(original.joint[at][h]!=weights[h].first)fail("mapped known actual role weight ID mismatch");}
       for(size_t h=0;h<body::INFLUENCES;++h)wmax=std::max(wmax,std::fabs(c.expected_weights[at][h]-original.weight[at][h]));
    }
 }
 if(nmax>1e-5f||uvmax>1e-6f||wmax>2e-6f)fail("exact source-fit normal/chart/weights mismatch");
 std::map<std::array<uint32_t,3>,size_t> rawKeys,oldKeys;auto key=[](std::array<uint32_t,3> t){std::sort(t.begin(),t.end());return t;};
 for(size_t i=0;i<p.idx.size();i+=6){auto a=p.idx[i],b=p.idx[i+1],d=p.idx[i+2];if(a>=n||b>=n||d>=n||a==b||a==d||b==d||p.idx[i+3]!=a||p.idx[i+4]!=d||p.idx[i+5]!=b)fail("exact adjacent source reverse pairs required");
   if(!rawKeys.emplace(key({tofit[a],tofit[b],tofit[d]}),2).second)fail("duplicate source root point set");}
 for(size_t i=0;i<original.idx.size();i+=3)++oldKeys[key({original.idx[i],original.idx[i+1],original.idx[i+2]})];
 if(rawKeys!=oldKeys||rawKeys.size()!=roots)fail("original fitted underlying exact pair topology mismatch");
 Fitted f=original;for(size_t i=0;i<p.idx.size();++i)f.idx[i]=tofit[p.idx[i]];
 std::ofstream rec(receipt,std::ios::binary);if(!rec)fail("fallback receipt unavailable");
 rec<<"root,mode,source_known_share,base_top4_dropped_share,max_l1_change_vs_official_corner,role_hash_0,w0,role_hash_1,w1,role_hash_2,w2,role_hash_3,w3\n";
 rec.precision(9);size_t partial=0,open=0;float worst=0,droppedmax=0;
 for(size_t r=0;r<roots;++r){const auto a=f.idx[r*6],b=f.idx[r*6+1],tip=f.idx[r*6+2];const float found=recognized[a];
    if(fallback[a]!=fallback[b]||fallback[a]!=fallback[tip]||std::fabs(recognized[b]-found)>2e-6f||std::fabs(recognized[tip]-found)>2e-6f)
       fail("inconsistent source recognized share within one root");
    std::string mode="mapped";float drop=0,drift=0;
    if(fallback[a]){
       ++open;mode="official_body_base_mid_top4";
       // Root center lies between the two real buried base vertices. Average their documented fit rows, deterministic top4.
       std::map<uint32_t,float> blend;
       for(auto v:{a,b})for(size_t h=0;h<body::INFLUENCES;++h)if(original.weight[v][h]>0)blend[original.joint[v][h]]+=.5f*original.weight[v][h];
       std::vector<std::pair<uint32_t,float>> w(blend.begin(),blend.end());std::sort(w.begin(),w.end(),[](auto&p,auto&q){return p.second!=q.second?p.second>q.second:p.first<q.first;});
       if(w.empty())fail("documented body fallback root has no actual body weights");if(w.size()>4)w.resize(4);
       float total=0;for(auto x:w)total+=x.second;drop=std::max(0.f,1.f-total);droppedmax=std::max(droppedmax,drop);
       std::array<uint32_t,body::INFLUENCES> joints{};std::array<float,body::INFLUENCES> weights{};
       for(size_t h=0;h<w.size();++h){joints[h]=w[h].first;weights[h]=w[h].second/total;}
       for(auto v:{a,b,tip}){
          std::map<uint32_t,float> delta;for(size_t h=0;h<body::INFLUENCES;++h){if(original.weight[v][h]>0)delta[original.joint[v][h]]-=original.weight[v][h];if(weights[h]>0)delta[joints[h]]+=weights[h];}
          float l1=0;for(auto [j,x]:delta)l1+=std::fabs(x);drift=std::max(drift,l1);
          f.joint[v]=joints;f.weight[v]=weights;c.expected_joints[v]=joints;c.expected_weights[v]=weights;
       }
       worst=std::max(worst,drift);
    }else if(found<.999998f){++partial;mode="known_share_renormalized";}
    rec<<r<<","<<mode<<","<<found<<","<<drop<<","<<drift;
    for(size_t h=0;h<4;++h)rec<<","<<f.joint[a][h]<<","<<f.weight[a][h];rec<<"\n";
 }
 rec.close();if(!rec)fail("fallback receipt write failed");
 std::cout<<"EXPLICIT APPROXIMATE ordinary source mapping roots="<<roots<<" full="<<(roots-open-partial)<<" partial_renormalized="<<partial<<" official_body_mid_top4="<<open<<" max_top4_dropped_share="<<droppedmax<<" max_L1_delta_vs_official_fitted_corner="<<worst<<"\n";
 if(original.posed != (open==0))fail("official fit posed flag does not match independently counted missing-source fallback");
 for(size_t i=0;i<native.size();++i)if(source_share[i]>0)std::cout<<"MAP "<<raw.bones[i].name<<" -> "<<mapping[i]<<" hash="<<native[i]<<" share="<<source_share[i]<<"\n";
 std::cout<<"RESTORE "<<roots<<" exact root pairs P_error_mm="<<pmax*1000<<" N_error="<<nmax<<" UV_error="<<uvmax<<" source_mapped_W_error="<<wmax<<"\n";
 return {f,c};
}
static void audit(const kit::Result& result,const Fitted& f,const kit::Frames& fr,const std::vector<V3>& quant,size_t roots){
 size_t nfiles=0,ngeos=0;
 for(auto file:fs::directory_iterator(result.dir)){auto path=file.path();if(path.extension()!=".zdd")continue;++nfiles;
    auto raw=read_file(path,64<<20,"private generated kit");Bytes b(raw);const size_t sys=b.u32(8)&0x7ffffff0u;zdd::Drawable d(std::vector<uint8_t>(raw.begin()+16,raw.end()),sys,u8(path.stem()));
    auto palettes=d.palettes();if(palettes.empty())fail("no actual geometry palette");auto pal=d.palette_values(palettes[0]);for(auto& q:palettes)if(d.palette_values(q)!=pal)fail("host palette disagreement");
    std::vector<uint8_t> ordered;for(auto j:pal)push<uint32_t>(ordered,j);
    if(pal.size()!=86||sha256_hex(ordered)!="a6c191f8686950d452f0f0adc3252190b4114617de9b9ccf677a7c865a5b029a")fail("actual independent exact same ordered palette required for shared carrier research");
    for(size_t gi=0;gi<d.geos.size();++gi){const auto g=d.geometry(gi);++ngeos;float nmax=0,uvmax=0,pmax=0,wmax=0,umin=1e30;size_t bad=0;
       if(g.nv!=roots*3||g.tris.size()!=roots*2||fr.ids.size()!=g.nv||!g.stream(2)||!g.stream(3)||g.stream(11)||g.stream(19))fail("actual exact pinned carrier slot/geometry schema changed");
       std::vector<std::array<uint32_t,3>> want,got=g.tris;for(size_t i=0;i<f.idx.size();i+=3)want.push_back({f.idx[i],f.idx[i+1],f.idx[i+2]});
       for(auto&t:got)for(auto&i:t)i=fr.ids[i];std::sort(want.begin(),want.end());std::sort(got.begin(),got.end());if(want!=got)fail("actual oriented source replay");
       size_t used=std::set<uint16_t>(g.meshlets.remap.begin(),g.meshlets.remap.end()).size();if(used!=g.nv||g.meshlets.nremap>65535||g.meshlets.ntri>65535)fail("actual meshlet limits/unused points");
       for(size_t i=0;i<g.nv;++i){auto s=fr.ids[i];uint32_t word=Bytes(*g.stream(2)).u32(i*4);bool valid=false;auto n=zdd::octa_decode(word,&valid);
          if(!valid||(word&0xfffff)!=(zdd::octa_encode(fr.N[i])&0xfffff))fail("actual encoded source normal");
          nmax=std::max(nmax,angle(n,f.nrm[s]));pmax=std::max(pmax,len(sub(g.pos[i],f.pos[s])));if(g.pos[i]!=quant[s])fail("actual position readback");
          for(int h=0;h<2;++h)uvmax=std::max(uvmax,std::fabs(g.uv0[i][h]-f.uv[s][h]));
          std::map<uint32_t,float> source;for(size_t h=0;h<body::INFLUENCES;++h)if(f.weight[s][h]>0)source.emplace(f.joint[s][h],f.weight[s][h]);
          std::map<uint32_t,int> packed;int sum=0;
          for(int set=0;set<2;++set)if(g.stream(6+set)){auto&W=*g.stream(6+set);auto&J=*g.stream(8+set);for(int h=0;h<4;++h){auto w=W[i*4+h],j=J[i*4+h];sum+=w;if(w){if(j>=pal.size()||!source.count(pal[j]))fail("actual wrong native role joint substitution");packed[pal[j]]+=w;}}}
          if(sum!=255||packed.empty()||packed.size()>4)fail("actual native weight sum/lanes");
          for(auto [j,w]:source){float e=std::fabs(float(packed[j])/255.f-w);wmax=std::max(wmax,e);if(e>1.f/255.f+2e-6f)fail("actual weight quantization or fallback mismatch");}
       }
       for(auto t:g.tris){auto a=g.uv0[t[0]],b=g.uv0[t[1]],c=g.uv0[t[2]];float area=std::fabs((b[0]-a[0])*(c[1]-a[1])-(b[1]-a[1])*(c[0]-a[0]))*.5f*2048.f*2048.f;umin=std::min(umin,area);if(area<4.f)++bad;}
       float predicted=0;for(size_t i=0;i<quant.size();++i)predicted=std::max(predicted,len(sub(quant[i],f.pos[i])));if(bad||uvmax>1.f/8192||predicted>5e-5f||pmax>predicted+1e-8f||nmax>.30f)fail("actual exact quantizer/source chart/normal tolerance");
       std::cout<<u8(path.filename())<<" geom="<<gi<<" nv="<<g.nv<<" nt="<<g.tris.size()<<" refs="<<g.meshlets.nremap<<" meshlets="<<g.meshlets.n<<" N_max_deg="<<nmax<<" UV_error="<<uvmax<<" UV_min_texels2="<<umin<<" P_error_mm="<<pmax*1000<<" W_error="<<wmax<<" palette="<<pal.size()<<" exact_native_roles=1 exact_oriented=1 PASS\n";
    }}
 if(!nfiles||nfiles%3||ngeos!=nfiles/3*4)fail("actual native detail count");
 std::cout<<"KIT_GEOMETRY_READBACK_PASS files="<<nfiles<<" geos="<<ngeos<<"\n";
}
int main(int argc,char**argv){try{
 if(argc!=11||std::string(argv[6])!="--allow-documented-body-fallback"||std::string(argv[9])!="--use-pinned-shared-picture"||std::string(argv[10])!="--use-pinned-common-role-palette86")fail("explicit isolated job, source identity, body fallback, shared pool and role palette pin required");
 const auto root=fs::canonical(fs::path(argv[0])).parent_path().parent_path();const auto cwd=fs::canonical(fs::current_path());
 if(u8(root.filename())!="private-multi-role-v23"||cwd.parent_path()!=fs::canonical(root/"jobs")||fs::canonical(fs::path(argv[1]))!=cwd)fail("not exact private job directory");
 fs::path base(argv[1]);auto source=base/"owned.glb",plugins=base/"p",fitdir=base/"fit",out=base/"native-approved-shared";
 const std::string kind=argv[2],sha=argv[3],name=argv[5];size_t roots=std::stoull(argv[4]);if(roots<2||roots>20000||name.size()<3||name.size()>24||name.find_first_not_of("abcdefghijklmnopqrstuvwxyz0123456789")!=std::string::npos||sha.size()!=64||sha.find_first_not_of("0123456789abcdef")!=std::string::npos)fail("explicit bounded source identity");
 Kind k=Kind::Top;if(kind=="top")k=Kind::Top;else if(kind=="bottom")k=Kind::Bottom;else if(kind=="shoes")k=Kind::Shoes;else if(kind=="vest")k=Kind::Vest;else fail("unsupported designated logical kind");
 uint64_t size=0;if(pipe::file_sha256(source,size)!=sha)fail("explicit source SHA mismatch");if(fs::exists(out))fail("never overwrite private results");
 const ref::Set refs=ref::load(plugins,{},1);if(!refs.has_carrier()||!refs.has_body())fail("actual pinned reference roles required");
 std::vector<std::string> notes;std::vector<uint32_t> palette;auto body=pipe::body_for(plugins,{},1,notes,&palette);if(!body.real)fail("actual Jason native body required");
 fs::create_directory(out);Job job;job.progress=[](int p,const std::string&s){std::cout<<"PROGRESS "<<p<<" "<<s<<"\n"<<std::flush;};
 Plan plan;plan.sex=1;plan.kind=k;plan.source=source;plan.source_size=size;plan.source_sha256=sha;plan.finished=true;plan.parts={0};plan.colours=8;plan.label="Stand-In fur";
 auto raw=src::Gltf(source,job).run();if(raw.parts.size()!=1||raw.parts[0].pos.size()!=roots*3||raw.parts[0].idx.size()!=roots*6)fail("explicit owned source count");
 const std::string sharedsha=argv[7],key=argv[8];if(sharedsha.size()!=64||sharedsha.find_first_not_of("0123456789abcdef")!=std::string::npos||key.size()!=16||key.find_first_not_of("0123456789abcdef")!=std::string::npos)fail("canonical shared picture expected identity");
 auto shared=private_shared::validated(read_file(base/"shared-picture.ttpf",pool::MOST,"pinned shared own picture"),raw,sharedsha,std::stoull(key,nullptr,16),std::cout);
 std::string id;Fitted f0;
 if(fs::exists(fitdir)){
   // Reuse only the exact prior first strict fit with source identity and original MGF hash.
   if(sha!="b31884584540b7f1a6c793f7b8ab0b3aaea95865cda52592f7442805cdcec4c0")fail("no arbitrary previous fit reuse");
   auto bytes=read_file(fitdir/"fit.mgf",64<<20,"prior exact private fit");id=sha256_hex(bytes);
   if(id!="106b450ff79c33a02da315604298fa97e8150f22242263222f20fae12b231e23")fail("prior strict fit hash");
   f0=mgf_read(bytes);
 }else{
   fs::create_directory(fitdir);auto fit=pipe::fit(plan,plugins,job);id=pipe::write_fit(fit,fitdir);write_text_atomic(fitdir/"plan.txt",plan.text());
   f0=mgf_read(read_file(fitdir/"fit.mgf",64<<20,"private fitted shape"));
 }
 if(!f0.real_body||f0.sex!=1||!f0.adjust.identity())fail("actual unchanged real role fit required");
 auto [f,c]=restore(f0,raw,body,roots,out/"source-ordinary-fallback-receipt.csv");
 auto pinned_palette=read_file(base/"common-role-palette86.bin",344,"pinned common role joint table");
 if(pinned_palette.size()!=344||sha256_hex(pinned_palette)!="a6c191f8686950d452f0f0adc3252190b4114617de9b9ccf677a7c865a5b029a")fail("actual shared ordered role palette86 SHA pin");
 for(size_t i=0;i<86;++i)c.private_common_palette.push_back(Bytes(pinned_palette).u32(i*4));
 std::cout<<"PINNED_SHARED_ROLE_PALETTE86 a6c191f8686950d452f0f0adc3252190b4114617de9b9ccf677a7c865a5b029a exact no-substitution guard enabled\n";
 auto mgf=mgf_write(f);write_file_atomic(out/"pair-source-restored.mgf",mgf);std::cout<<"FIT_SHA "<<id<<" RESTORED_SHA "<<sha256_hex(mgf)<<"\n";
 auto quant=quantize(f);auto fr=kit::authored_pair_multi_frames(quant,f,f.uv,c);if(fr.ids.size()!=roots*3||fr.tri.size()!=roots*2)fail("private pair frame allocation");
 // Keep ordinary official fit picture as prior evidence, but all independent source groups must bind exact same approved native own-picture bytes/key.
 auto fit_picture=pool::read(read_file(fitdir/picnote::PICTURE_NAME,pool::MOST,"ordinary private fit picture"));if(fit_picture.empty())fail("actual official own-picture fit required");
 auto result=kit::build(f,refs,palette,name,"Stand-In fur",out,job,&shared,nullptr,&c);
 if(read_file(result.dir/picnote::PICTURE_NAME,pool::MOST,"generated shared own picture")!=shared.bytes)fail("shared picture bytes changed");
 audit(result,f,fr,quant,roots);std::cout<<"PRIVATE APPROXIMATE NATIVE BUILD+READBACK PASS, not game approval\n";return 0;
 }catch(const std::exception&e){std::cerr<<"REFUSE "<<e.what()<<"\n";return 1;}}


