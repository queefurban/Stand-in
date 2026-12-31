// Private native packing verification; no asset file output. stdout is binary only.
#include "gs_drawable.hpp"
#include <iostream>
#include <iterator>
#include <fcntl.h>
#include <io.h>
int main(){
 try {
  _setmode(_fileno(stdin),_O_BINARY); _setmode(_fileno(stdout),_O_BINARY);
  uint32_t virt=0,expected=0;
  if(!std::cin.read(reinterpret_cast<char*>(&virt),4) || !std::cin.read(reinterpret_cast<char*>(&expected),4))return 2;
  std::vector<uint8_t> raw((std::istreambuf_iterator<char>(std::cin)),{});
  mgs::zdd::Drawable d(raw,virt,"private-unchanged-groups");
  if(d.geos.size()!=expected||d.tilted_boxes().size()!=expected)return 3;
  auto [bytes,v]=d.write();
  mgs::zdd::Drawable b(bytes,v,"private-unchanged-groups-readback");
  if(b.geos.size()!=expected||b.tilted_boxes().size()!=expected)return 4;
  if(bytes.size()+16>64ull*1024*1024)return 5;
  uint32_t vv=uint32_t(v);std::cout.write(reinterpret_cast<char*>(&vv),4);std::cout.write(reinterpret_cast<char*>(bytes.data()),bytes.size());
  return 0;
 }catch(std::exception const&e){std::cerr<<e.what()<<"\n";return 1;}
}
