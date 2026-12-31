// Private public OpenRage semantic-shader and RT validator for multi-group aggregate.
use std::{env,fs,io::{self,Read},collections::BTreeMap};
use or_io::container::rpf::Rpf9Role;
use or_io::gta6::headerless::{model_shaders,trace_words_of_entry,TraceWords,Shader,TraceGeometry};
fn state(v:&[u8])->(Vec<(String,Vec<Shader>)>,TraceWords){
 let shader=model_shaders(Rpf9Role::Dictionary,v).expect("model_shaders");assert_eq!(shader.len(),1);
 let p=u64::from_le_bytes(v[0x20..0x28].try_into().unwrap())as usize&0x0fffffff;
 let code=u32::from_le_bytes(v[p..p+4].try_into().unwrap());let tr=trace_words_of_entry(v,code).expect("trace").expect("entry");
 (shader,tr)
}
fn read(p:&str)->(Vec<(String,Vec<Shader>)>,TraceWords){
 let b=fs::read(p).unwrap();assert_eq!(&b[..4],b"RSC8");let v=u32::from_le_bytes(b[8..12].try_into().unwrap())as usize&0x7ffffff0;state(&b[16..16+v])
}
fn main(){
 let args:Vec<_>=env::args().collect();assert!(args.len()>1);
 let mut buf=Vec::new();io::stdin().read_to_end(&mut buf).unwrap();let v=u32::from_le_bytes(buf[..4].try_into().unwrap())as usize;let (shader,trace)=state(&buf[4..4+v]);
 let mut groups:BTreeMap<usize,Vec<TraceGeometry>>=BTreeMap::new();
 for a in &args[1..]{
  let x:Vec<_>=a.splitn(3,'|').collect();assert_eq!(x.len(),3);let li:usize=x[0].parse().unwrap();let si:usize=x[1].parse().unwrap();
  let (sh,tr)=read(x[2]);assert_eq!(shader,sh);assert_eq!(trace.shaders,tr.shaders);assert_eq!(trace.level_word,tr.level_word);
  let m=&tr.levels[si].as_ref().unwrap()[0];assert_eq!(m.geometries.len(),1);
  let c=&trace.levels[li].as_ref().unwrap()[0];assert_eq!(c.render_mask,m.render_mask);
  groups.entry(li).or_default().push(m.geometries[0]);
 }
 let mut keys=std::collections::BTreeSet::new();let mut n=0;
 for li in 0..4{
  match (&trace.levels[li],groups.get(&li)){
   (None,None)=>{},(Some(models),Some(expected))=>{
     assert_eq!(models.len(),1);let m=&models[0];assert_eq!(m.geometries.len(),expected.len());
     for(i,(g,s))in m.geometries.iter().zip(expected).enumerate(){assert_eq!(g.shader,s.shader);assert_eq!(g.vertex_count,s.vertex_count);assert_eq!(g.triangle_count,s.triangle_count);assert!(keys.insert(g.key_word));println!("LOD{li}/geometry{i}: {} vertices, {} triangles, key {:#x}, mask {:#x}",g.vertex_count,g.triangle_count,g.key_word,m.render_mask);n+=1;}
   },_=>panic!("active LOD layout differs")
  }
 }
 println!("PASS {n} exact shader/material/texture-key/RT count/group records, unique geometry keys and exact render masks/root RT word");
}
