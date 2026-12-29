// Stand-In's preview shader follows engine/atlas.py. Source input is an unbaked
// VRM; converted sheets have already had every material setting applied.
import * as THREE from 'three';

export const ROUGH = Object.freeze({ matte:232, normal:206, satin:165, shiny:120, wet:92 });
export const roughness = p => (Object.hasOwn(ROUGH,p) ? ROUGH[p] : ROUGH.normal) / 255;

export function tuneMaterial(m) {
  const u = {
    siBase: {value:new THREE.Vector2(1,1)}, siStrength: {value:1}, siExposure:{value:1},
    siMask:{value:0}, siReach:{value:.35}, siTones:{value:Array.from({length:6},()=>new THREE.Vector3())}
  };
  m.onBeforeCompile = s => {
    Object.assign(s.uniforms,u);
    s.fragmentShader = `
uniform vec2 siBase;
uniform float siStrength, siExposure, siReach;
uniform int siMask;
uniform vec3 siTones[6];
vec2 siLimit(vec2 xy) { return xy * min(1., .98 / max(1e-6, length(xy))); }
vec3 siTone(vec3 c) { return vec3(.3*dot(c,vec3(.299,.587,.114)), (c.b-c.g)*.5,(c.r-c.g)*.5); }
` + s.fragmentShader
      .replace('#include <normal_fragment_maps>', THREE.ShaderChunk.normal_fragment_maps.replace(
        'mapN.xy *= normalScale;', `
        mapN.xy = siLimit(siLimit(mapN.xy * siBase) * siStrength);
        mapN.z = sqrt(max(0., 1. - dot(mapN.xy, mapN.xy)));`))
      .replace('#include <emissivemap_fragment>', THREE.ShaderChunk.emissivemap_fragment + `
        #ifdef USE_EMISSIVEMAP
        if (siMask > 0) {
          vec3 tone = siTone(sRGBTransferOETF(vec4(emissiveColor.rgb,1.)).rgb);
          float f = max(.02,.4*siReach), w=0.;
          for (int i=0;i<6;i++) if(i < siMask) {
            float t=clamp((f-distance(tone,siTones[i]))/(f*.35),0.,1.);
            w=max(w,t*t*(3.-2.*t));
          }
          totalEmissiveRadiance *= w;
        }
        #endif
        totalEmissiveRadiance = min(totalEmissiveRadiance,vec3(siExposure));`);
  };
  m.customProgramCacheKey = () => 'standin-draft-v1';
  return u;
}

export function setGlowMask(u,s) {
  const keys = s?.how === 'color' ? (s.colors || []).slice(0,6) : [];
  u.siMask.value = keys.length;
  u.siReach.value = s?.range ?? .35;
  keys.forEach((v,i)=>{
    const [r,g,b] = [1,3,5].map(k=>parseInt(v.slice(k,k+2),16)/255);
    u.siTones.value[i].set(.3*(.299*r+.587*g+.114*b),(b-g)*.5,(r-g)*.5);
  });
}

// model_s.tex = <uint32 LE width,height> then top-first RGBA bytes. No sRGB
// decoding: Three's roughnessMap already samples the converter's green channel.
export async function readSurface(url) {
  const r = await fetch(url);
  if (!r.ok) throw new Error('Converted surface sheet unavailable.');
  const max=8+2048*2048*4;
  if (Number(r.headers?.get('Content-Length'))>max) throw new Error('Converted surface sheet is too large.');
  const a = await r.arrayBuffer();
  if (a.byteLength < 8) throw new Error('Truncated converted surface sheet.');
  const view = new DataView(a), w=view.getUint32(0,true), h=view.getUint32(4,true);
  // Older builds use 256²; current builds use 1024². Check before allocation.
  if (!w || !h || w>2048 || h>2048 || a.byteLength !== 8+w*h*4) throw new Error('Invalid converted surface sheet.');
  const tex = new THREE.DataTexture(new Uint8Array(a,8),w,h,THREE.RGBAFormat);
  tex.flipY=false; tex.magFilter=THREE.LinearFilter; tex.minFilter=THREE.LinearMipmapLinearFilter;
  tex.generateMipmaps=true; tex.wrapS=tex.wrapT=THREE.RepeatWrapping; tex.needsUpdate=true;
  return tex;
}

