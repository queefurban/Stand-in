// SPDX-License-Identifier: GPL-3.0-or-later
// Any avatar: writes the coat colour picture with the pinned public Modmee writer.
// canonical RGB only; does NOT write a kit or load game/native runtime.
#include "garment_studio/gs_pool.hpp"
#include <iostream>
int main(int argc,char** argv) {
 using namespace mgs;
 try {
  if(argc != 3) fail("usage: common-pool-proof canonical.rgb new-output-dir");
  fs::path in=argv[1],out=argv[2];
  if(fs::exists(out)) fail("output exists");
  auto raw=read_file(in,12582912,"canonical RGB");
  if(raw.size()!=12582912)
    fail("wrong pinned source canvas");
  bc1::Picture pixels;
  pixels.resize(size_t(bc1::SIDE)*bc1::SIDE);
  for(size_t i=0;i<pixels.size();++i)
    for(size_t k=0;k<3;++k)pixels[i][k]=raw[i*3+k];
  Job job;
  auto levels=bc1::levels(pixels,job);
  if(levels.size()!=bc1::LEVELS) fail("unexpected levels");
  auto pool=pool::write(levels,job);
  auto check=pool::head(pool.bytes);
  if(check.keys!=pool.keys || check.own!=pool.own || pool::read(pool.bytes)!=levels)
    fail("actual native pool roundtrip");
  auto note=picnote::of(pool.bytes,pool.keys,pool.own);
  if(!picnote::wrong(note,pool.bytes).empty() || note.key()!=pool.keys[pool.own]) fail("native picture/CRC");
  if(!fs::create_directory(out))fail("new result folder refused");
  write_file_atomic(out/"picture.ttpf",pool.bytes);
  write_text_atomic(out/"picture.txt",picnote::text(note));
  auto kept=read_file(out/"picture.ttpf",pool::MOST,"actual picture file");
  if(kept!=pool.bytes || pool::read(kept)!=levels)fail("native picture write and reopen");
  std::cout<<"CANONICAL_NATIVE_POOL_PASS "<<sha256_hex(kept)<<" bytes "<<kept.size()<<" own "<<hex64(pool.keys[pool.own])<<" levels "<<levels.size()<<'\n';
  return 0;
 } catch(const std::exception&x) {std::cerr<<"REFUSE "<<x.what()<<'\n';return 1;}
}
