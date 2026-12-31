"""Reads the points, weights and bone lists of a finished coat file."""
import struct
import numpy as np
import zdr, skinned_drawable as sd


def geoms(f):
    b=open(f,'rb').read();v=struct.unpack_from('<I',b,8)[0]&0x7ffffff0;Rz=zdr.Resource(b[16:],v);e=sd.read_pg_dictionary(Rz);dr=zdr.Drawable(Rz,e[0][1]);out=[]
    for li,ms in enumerate(dr.lods):
        for m in ms or []:
            for g in m.geometries:
                vb=bytes(Rz.gfx[g.vb.data:g.vb.data+g.vb.count*g.vb.stride]);nv=g.vertices;sec={}
                for i in range(23):
                    z=struct.unpack_from('<I',vb,4*i)[0]
                    if z:sec[i]=(2*(z>>8),z&255)
                q=np.frombuffer(vb,'<u8',nv,128);F=np.column_stack([(((q>>16)&65535)<<8)|(q&255),(((q>>32)&65535)<<8)|((q>>8)&255),q>>48])
                pos=(F.astype(float)*np.array(struct.unpack_from('<3f',vb,0x70))+np.array(struct.unpack_from('<3f',vb,0x60)))[:,[1,2,0]]
                W=np.concatenate([np.frombuffer(vb,'u1',4*nv,sec[s][0]).reshape(nv,4) for s in (6,7) if s in sec],1)
                J=np.concatenate([np.frombuffer(vb,'u1',4*nv,sec[s][0]).reshape(nv,4) for s in (8,9) if s in sec],1)
                pal=sd.read_model_palette(Rz,m.at,g.at)
                out.append(dict(lod=li,nv=nv,pos=pos,W=W,J=J,pal=list(pal.hashes),sec=sec,vb=g.vb.data,virt=v,g=g,size=len(vb)))
    return out,Rz,b
