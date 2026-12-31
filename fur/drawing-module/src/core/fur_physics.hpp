#pragma once
// Isolated Stand-In prototype. No dependency on native carrier or game APIs.
// Coordinates in metres, seconds, m/s. Host must supply the already animated
// root/tip in the same local frame, and local-space environmental drive.
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <limits>
#include <cstddef>
#if defined(__AVX2__)
#include <immintrin.h>
#endif

namespace fur {
struct Vec3 {
    float x=0,y=0,z=0;
    Vec3 operator+(Vec3 b) const {return {x+b.x,y+b.y,z+b.z};}
    Vec3 operator-(Vec3 b) const {return {x-b.x,y-b.y,z-b.z};}
    Vec3 operator*(float k) const {return {x*k,y*k,z*k};}
};
inline bool finite(Vec3 v){return std::isfinite(v.x)&&std::isfinite(v.y)&&std::isfinite(v.z);}
inline float dot(Vec3 a,Vec3 b){return a.x*b.x+a.y*b.y+a.z*b.z;}
inline float length(Vec3 a){return std::sqrt(dot(a,a));}
inline Vec3 safe(Vec3 v){return finite(v)&&std::abs(v.x)<1e4f&&std::abs(v.y)<1e4f&&std::abs(v.z)<1e4f?v:Vec3{};}
inline float bounded(float v,float lo,float hi,float fallback=0.f){
    return std::isfinite(v)?std::clamp(v,lo,hi):std::clamp(fallback,lo,hi);
}
inline Vec3 clamp_len(Vec3 v,float cap){
    v=safe(v);
    const float l=length(v);
    return l>cap&&l>1e-8f?v*(cap/l):v;
}
struct Basis { // zone's unit axes in world coordinates; host owns pose validation
    Vec3 x{1,0,0},y{0,1,0},z{0,0,1};
    bool valid() const {
        return finite(x)&&finite(y)&&finite(z)&&
             std::abs(dot(x,x)-1)<.01f&&std::abs(dot(y,y)-1)<.01f&&std::abs(dot(z,z)-1)<.01f&&
             std::abs(dot(x,y))<.01f&&std::abs(dot(y,z))<.01f&&std::abs(dot(x,z))<.01f;
    }
    Vec3 local(Vec3 w) const {return {dot(w,x),dot(w,y),dot(w,z)};}
};
struct Inputs {
    Vec3 wind_world{};                  // Existing effective wind/environment, not guessed actual weather.
    Vec3 velocity_world{};              // actual character velocity, not displacement per tick
    float wetness=0.f;                   // [0,1]
    float dt=0.f;
    bool active=false;                  // valid owner and accepted coherent source pose
    bool reset=false;                   // teleport, owner/epoch/asset change, camera fold, discontinuity
};
struct Frame {
    Vec3 airflow{},acceleration{};
    float wetness=0,dt=0;
    bool active=false,reset=true;
};
// Existing Stand-In Air.force uses relative airflow divided by 8. Use this
// adapter when sampling Air rather than Motion.sample; subtracting velocity
// again would double movement.
inline Frame from_normalized_air(Vec3 air_div8,Vec3 acceleration_m_s2,float wetness,float dt,bool active,bool reset){
    Frame f;
    if(!active||reset||!finite(air_div8)||!finite(acceleration_m_s2)||!std::isfinite(dt)||dt<=0||dt>.25f)return f;
    f.airflow=clamp_len(air_div8*8.f,40);f.acceleration=clamp_len(acceleration_m_s2,35);
    f.wetness=bounded(wetness,0,1);f.dt=dt;f.active=true;f.reset=false;
    return f;
}
struct Motion {
    Vec3 previous_velocity{};
    Vec3 accel_smooth{};
    bool seeded=false;
    void clear(){*this={};}
    Frame sample(Inputs in){
        Frame f;
        f.wetness=bounded(in.wetness,0,1);
        // Refuse bad frames, don't 'catch up' on a hitch or stale pose.
        if(!in.active||in.reset||!std::isfinite(in.dt)||in.dt<=0||in.dt>.25f||!finite(in.velocity_world)||!finite(in.wind_world)){
            clear();return f;
        }
        f.active=true;f.dt=in.dt;f.reset=!seeded;
        const Vec3 v=clamp_len(in.velocity_world,35);
        f.airflow=clamp_len(clamp_len(in.wind_world,30)-v,40);
        if(seeded){
            const Vec3 a=clamp_len((v-previous_velocity)*(1.f/in.dt),35);
            const float k=-std::expm1(-in.dt*16.f); // low pass acceleration, constant dt response
            accel_smooth=accel_smooth+(a-accel_smooth)*k;
        } else accel_smooth={};
        f.acceleration=accel_smooth;
        previous_velocity=v;seeded=true;
        return f;
    }
};
struct Params {
    float hz=3.f;                       // natural frequency; lower for long fluffy fur
    float max_lean_deg=28.f;             // never approaches a fold/flip
    float airflow_gain=.085f;            // dimensionless tangent per m/s
    float accel_gain=.025f;              // dimensionless tangent per m/s^2
    float wet_stiffness=1.6f;            // stronger damping / faster settling, lower movement amplitude
    float wet_amplitude=.28f;            // motion multiplier at fully wet
};
struct Region {
    Vec3 bend{},rate{};                  // dimensionless tangent vector in zone-local coordinates
    void clear(){*this={};}
    // lod_strength attenuates the goal at distance, zero disables and clears.
    // local_inertial_acceleration may include centripetal/rotation from coherent zone pose if measured.
    Vec3 step(const Frame& f,const Basis& basis,Params p,float lod_strength=1.f,
              Vec3 local_inertial_acceleration={}){
        const float lod=bounded(lod_strength,0,1);
        if(!f.active||f.reset||lod<=0||!basis.valid()||!finite(bend)||!finite(rate)||
            !std::isfinite(f.dt)||f.dt<=0||f.dt>.25f){clear();return bend;}
        const float wet=bounded(f.wetness,0,1);
        const float stiff=1.f+wet*(bounded(p.wet_stiffness,1,3,1.6f)-1.f);
        const float amp=1.f+wet*(bounded(p.wet_amplitude,0,1,.28f)-1.f);
        const float max_lean=bounded(p.max_lean_deg,0,45,28)*.01745329252f;
        const float cap=std::tan(max_lean);
        const float omega=6.28318530718f*bounded(p.hz,.25f,12.f,3.f)*stiff;
        const Vec3 drive=basis.local(clamp_len(f.airflow,40))*bounded(p.airflow_gain,0,.5f,.085f)
            -(basis.local(clamp_len(f.acceleration,35))+clamp_len(local_inertial_acceleration,35))*
            bounded(p.accel_gain,0,.25f,.025f);
        const Vec3 target=clamp_len(drive*(amp*lod),cap);
        const Vec3 e=bend-target;
        const Vec3 b=rate+e*omega;
        const float decay=std::exp(-omega*f.dt);
        // Closed-form critically damped response for constant target over this frame.
        bend=target+(e+b*f.dt)*decay;
        rate=(rate-b*(omega*f.dt))*decay;
        const float l=length(bend);
        if(l>cap&&l>1e-8f){
            const Vec3 normal=bend*(1.f/l);
            bend=normal*cap;
            const float out=dot(rate,normal);
            if(out>0)rate=rate-normal*out; // prevent outward windup at hard bound
        }
        if(!finite(bend)||!finite(rate)){clear();}
        return bend;
    }
};
// Bend the current animated tip relative to its own root. Both must be in the
// same zone-local space as tangent (or all three transformed into world).
// Root vertices are never passed here. Length is retained even at maximum sway.
inline Vec3 bend_tip(Vec3 root,Vec3 rest_tip,Vec3 tangent,float flex=1.f){
    if(!finite(root)||!finite(rest_tip)||!finite(tangent))return rest_tip;
    const Vec3 d=rest_tip-root;
    const float len=length(d);
    if(!std::isfinite(len)||len<1e-8f)return rest_tip;
    const float a=bounded(flex,0,1);
    if(a==0)return rest_tip;
    const Vec3 axis=d*(1.f/len);
    tangent=clamp_len(tangent,1);
    const Vec3 projected=(tangent-axis*dot(tangent,axis))*a;
    const Vec3 next=axis+projected;
    const float n=length(next);
    if(!std::isfinite(n)||n<1e-8f)return rest_tip;
    return root+next*(len/n);
}


// Optional arbitrary-avatar floor. surface_normal must be local to root/tip.
// Keeps at least fraction of authored normal elevation when authored groom is
// above skin. Already-inward authored strands are not repaired here; the
// converter should reject/report them. Guarantees against a local tangent
// plane only, not nearby polygons, harness, or articulated collision volumes.
inline Vec3 local_contact_floor(Vec3 root,Vec3 rest_tip,Vec3 bent,Vec3 surface_normal,float keep_elevation=.15f){
    if(!finite(root)||!finite(rest_tip)||!finite(bent)||!finite(surface_normal))return rest_tip;
    const float nl=length(surface_normal);const float l=length(rest_tip-root);
    if(nl<1e-8f||l<1e-8f||!std::isfinite(nl)||!std::isfinite(l))return rest_tip;
    const Vec3 n=surface_normal*(1.f/nl), rest=(rest_tip-root)*(1.f/l);
    const float authored=dot(rest,n);
    if(authored<0)return rest_tip; // invalid authored strand; do not invent corrective bend
    const float floor=std::clamp(authored*bounded(keep_elevation,0,1,.15f),0.f,1.f);
    const Vec3 d=(bent-root)*(1.f/l);const float normal=dot(d,n);
    if(normal>=floor)return bent;
    Vec3 tangent=d-n*normal;float tl=length(tangent);
    if(tl<1e-8f){tangent=rest-n*authored;tl=length(tangent);if(tl<1e-8f)return rest_tip;}
    const Vec3 unit=tangent*(1.f/tl);
    return root+(n*floor+unit*std::sqrt(std::max(0.f,1.f-floor*floor)))*l;
}
inline Vec3 bend_tip_contact(Vec3 root,Vec3 rest_tip,Vec3 tangent,Vec3 surface_normal,float flex=1.f,float keep_elevation=.15f){
    if(flex==0)return rest_tip;
    return local_contact_floor(root,rest_tip,bend_tip(root,rest_tip,tangent,flex),surface_normal,keep_elevation);
}


// For the public path, authored normals can differ from the actual source
// triangle tangent plane. Guard BOTH. All vectors must be in the same current
// pose frame. In particular, geometric normal must be from the current
// deformed root triangle, not a cached bind-space guess.
struct ContactPlanes {
    Vec3 authored{},geometric{};
    float floorA=0,floorG=0;
    float len=0;
    bool valid=false;
};
inline ContactPlanes make_contact_planes(Vec3 root,Vec3 rest_tip,Vec3 authored_normal,
                                        Vec3 source_triangle_normal,float keep_elevation=.15f){
    ContactPlanes c;
    if(!finite(root)||!finite(rest_tip)||!finite(authored_normal)||!finite(source_triangle_normal))return c;
    const Vec3 d=rest_tip-root;
    const float l=length(d),la=length(authored_normal),lg=length(source_triangle_normal);
    if(!std::isfinite(l)||!std::isfinite(la)||!std::isfinite(lg)||l<1e-8f||la<1e-8f||lg<1e-8f)return c;
    c.authored=authored_normal*(1.f/la);c.geometric=source_triangle_normal*(1.f/lg);
    const float orientation=dot(c.authored,c.geometric);
    if(std::abs(orientation)<1e-6f)return c; // ambiguous orientation: freeze rather than guess
    if(orientation<0)c.geometric=c.geometric*(-1.f);
    c.len=l;
    const float keep=bounded(keep_elevation,0,1,.15f);
    const float aa=dot(d,c.authored),gg=dot(d,c.geometric);
    // An already-inward authored strand is not repaired by this physics pass,
    // but it must NEVER get worse. Positive strands retain part of elevation.
    c.floorA=aa<0?aa:aa*keep;
    c.floorG=gg<0?gg:gg*keep;
    c.valid=true;return c;
}
inline bool allowed_tip(const ContactPlanes& c,Vec3 root,Vec3 tip){
    if(!c.valid||!finite(tip))return false;
    const Vec3 d=tip-root;
    return dot(d,c.authored)>=c.floorA&&dot(d,c.geometric)>=c.floorG;
}
inline Vec3 dual_contact_floor(Vec3 root,Vec3 rest_tip,Vec3 bent,Vec3 authored_normal,
                              Vec3 source_triangle_normal,float keep_elevation=.15f){
    const ContactPlanes c=make_contact_planes(root,rest_tip,authored_normal,source_triangle_normal,keep_elevation);
    if(!c.valid||!finite(bent)||!allowed_tip(c,root,rest_tip))return rest_tip;
    if(allowed_tip(c,root,bent))return bent;
    const Vec3 from=(rest_tip-root)*(1.f/c.len);
    const Vec3 d=bent-root;const float l=length(d);
    if(l<1e-8f||!std::isfinite(l))return rest_tip;
    const Vec3 to=d*(1.f/l);
    // Conservative binary search on normalized chord from rest toward desired.
    // Only accepted (rounded!) points can become the result; always retain a
    // feasible lower bound. This preserves length and both planes, in contrast
    // to projecting first to one and then accidentally breaking the other.
    Vec3 best=rest_tip;float lo=0.f,hi=1.f;
    for(int i=0;i<16;++i){
        const float m=(lo+hi)*.5f;
        const Vec3 v=from+(to-from)*m;const float vl=length(v);
        if(vl<1e-8f||!std::isfinite(vl)){hi=m;continue;}
        const Vec3 t=root+v*(c.len/vl);
        if(allowed_tip(c,root,t)){best=t;lo=m;}else hi=m;
    }
    return best;
}
inline Vec3 bend_tip_dual_contact(Vec3 root,Vec3 rest_tip,Vec3 tangent,Vec3 authored_normal,
                                 Vec3 source_triangle_normal,float flex=1.f,float keep_elevation=.15f){
    if(flex==0)return rest_tip;
    return dual_contact_floor(root,rest_tip,bend_tip(root,rest_tip,tangent,flex),
                              authored_normal,source_triangle_normal,keep_elevation);
}
// Conservative isotropic bound for prevalidated prepared SoA batches. If
// |preparedField.tangent|*flex <= this cap, any bend direction remains within
// both half-spaces (subject to prepared axis/pose precision). A strand with
// an inward baseline gets zero bound: directional dual guard can still move
// it outward, but arbitrary-direction batch motion may not worsen it.
// Recompute with actual pose-updated normals on nonrigid skin deformation.
inline float dual_safe_tangent_cap(Vec3 root,Vec3 rest_tip,Vec3 authored_normal,
                                   Vec3 source_triangle_normal,float keep_elevation=.15f){
    const ContactPlanes c=make_contact_planes(root,rest_tip,authored_normal,source_triangle_normal,keep_elevation);
    if(!c.valid)return 0.f;
    const Vec3 d=rest_tip-root;
    const float a=dot(d,c.authored)/c.len,g=dot(d,c.geometric)/c.len;
    if(a<=0||g<=0)return 0.f;
    const float as=std::asin(std::clamp(a,-1.f,1.f))-std::asin(std::clamp(c.floorA/c.len,-1.f,1.f));
    const float gs=std::asin(std::clamp(g,-1.f,1.f))-std::asin(std::clamp(c.floorG/c.len,-1.f,1.f));
    // Float position roundoff can dominate extremely tiny strands or very
    // large coordinate magnitudes. Leave a conservative angular margin.
    const float pos=std::max({std::abs(root.x),std::abs(root.y),std::abs(root.z),std::abs(rest_tip.x),std::abs(rest_tip.y),std::abs(rest_tip.z)});
    const float margin=std::max(1e-4f,16.f*std::numeric_limits<float>::epsilon()*(1.f+pos)/c.len);
    const float angle=std::clamp(std::min(as,gs)-margin,0.f,.78539816339f);
    return std::tan(angle);
}
inline float dual_cap_flex(float authored_flex,float field_tangent_length,float cap){
    if(!std::isfinite(field_tangent_length)||!std::isfinite(cap)||field_tangent_length<0||cap<=0)return 0.f;
    float flex=bounded(authored_flex,0,1);
    return field_tangent_length>1e-8f?std::min(flex,cap/field_tangent_length):flex;
}

struct PreparedTip {
    Vec3 root{},axis{};
    float len=0;
};
inline bool prepare_tip(Vec3 root,Vec3 rest_tip,PreparedTip& out){
    if(!finite(root)||!finite(rest_tip))return false;
    const Vec3 d=rest_tip-root;
    const float l=length(d);
    if(!std::isfinite(l)||l<1e-8f)return false;
    out={root,d*(1.f/l),l};return true;
}
struct PreparedField { Vec3 tangent{}; float t2=0; };
inline PreparedField prepare_field(Vec3 tangent){
    const Vec3 t=clamp_len(tangent,1);
    return {t,dot(t,t)};
}
// Prevalidated immutable data. Rest axis may be cached across frames only if
// current local transform preserves the groom frame's length and direction.
// If skinning deforms the strand non-rigidly, recompute from that frame.
inline Vec3 bend_prepared(const PreparedTip& p,const PreparedField& field,float flex=1.f){
    const float a=flex; // contract: finite [0,1] from converter/validated data
    const float along=dot(field.tangent,p.axis);
    const Vec3 q=p.axis+(field.tangent-p.axis*along)*a;
    const float den=std::sqrt(std::max(1.f,1.f+a*a*(field.t2-along*along)));
    return p.root+q*(p.len/den);
}
// Caller-provided SoA arrays for one zone. N roots/axes/lengths already
// validated; optional flex is in [0,1]. Inputs and outputs must not alias.
struct Batch {
    const float* rx=nullptr; const float* ry=nullptr;const float* rz=nullptr;
    const float* ax=nullptr;const float* ay=nullptr;const float* az=nullptr;
    const float* len=nullptr;const float* flex=nullptr;
    float* tx=nullptr;float* ty=nullptr;float* tz=nullptr;
    size_t n=0;
};
inline bool bend_batch(const Batch& b,const PreparedField& field){
    if(!b.n)return true;
    if(!b.rx||!b.ry||!b.rz||!b.ax||!b.ay||!b.az||!b.len||!b.tx||!b.ty||!b.tz||
        !finite(field.tangent)||!std::isfinite(field.t2))return false;
    size_t i=0;
#if defined(__AVX2__)
    const __m256 vx=_mm256_set1_ps(field.tangent.x),vy=_mm256_set1_ps(field.tangent.y),vz=_mm256_set1_ps(field.tangent.z);
    const __m256 vt2=_mm256_set1_ps(field.t2),one=_mm256_set1_ps(1.f);
    const __m256 half=_mm256_set1_ps(.5f),onehalf=_mm256_set1_ps(1.5f);
    for(;i+8<=b.n;i+=8){
        const __m256 ax=_mm256_loadu_ps(b.ax+i),ay=_mm256_loadu_ps(b.ay+i),az=_mm256_loadu_ps(b.az+i);
        const __m256 al=_mm256_add_ps(_mm256_add_ps(_mm256_mul_ps(vx,ax),_mm256_mul_ps(vy,ay)),_mm256_mul_ps(vz,az));
        const __m256 f=b.flex?_mm256_loadu_ps(b.flex+i):one;
        const __m256 den=_mm256_max_ps(one,_mm256_add_ps(one,_mm256_mul_ps(_mm256_mul_ps(f,f),_mm256_sub_ps(vt2,_mm256_mul_ps(al,al)))));
        // Hardware reciprocal sqrt + one Newton correction (< ~2e-7 relative on this interval).
        __m256 inv=_mm256_rsqrt_ps(den);
        inv=_mm256_mul_ps(inv,_mm256_sub_ps(onehalf,_mm256_mul_ps(half,_mm256_mul_ps(den,_mm256_mul_ps(inv,inv)))));
        const __m256 gain=_mm256_mul_ps(_mm256_loadu_ps(b.len+i),inv);
        const __m256 qx=_mm256_add_ps(ax,_mm256_mul_ps(f,_mm256_sub_ps(vx,_mm256_mul_ps(ax,al))));
        const __m256 qy=_mm256_add_ps(ay,_mm256_mul_ps(f,_mm256_sub_ps(vy,_mm256_mul_ps(ay,al))));
        const __m256 qz=_mm256_add_ps(az,_mm256_mul_ps(f,_mm256_sub_ps(vz,_mm256_mul_ps(az,al))));
        _mm256_storeu_ps(b.tx+i,_mm256_add_ps(_mm256_loadu_ps(b.rx+i),_mm256_mul_ps(qx,gain)));
        _mm256_storeu_ps(b.ty+i,_mm256_add_ps(_mm256_loadu_ps(b.ry+i),_mm256_mul_ps(qy,gain)));
        _mm256_storeu_ps(b.tz+i,_mm256_add_ps(_mm256_loadu_ps(b.rz+i),_mm256_mul_ps(qz,gain)));
    }
#endif
    for(;i<b.n;++i){
        const Vec3 t=bend_prepared({{b.rx[i],b.ry[i],b.rz[i]},{b.ax[i],b.ay[i],b.az[i]},b.len[i]},field,b.flex?b.flex[i]:1.f);
        b.tx[i]=t.x;b.ty[i]=t.y;b.tz[i]=t.z;
    }
    return true;
}
} // namespace fur



