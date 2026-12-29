"""Preserve unambiguous authored shading creases when coincident seams are welded.
Topology and physical points remain shared. This does not invent normals for missing author data."""
import numpy as np

WELD=1e-5
HARD_DOT=.8  # >36.9 degree normal difference at the same geometric endpoint


def crease_pairs(positions, loop_vertex, loop_next, normals, faces):
    """Return pairs of loop indices along shared geometric edges with incompatible authored normals.

    Only two-face edges are eligible. In particular, two fully coincident double-sided sheets
    can have four incident faces on an interior edge; marking all of these would facet each sheet.
    UV seams with position-matched compatible normals still weld and smooth normally.
    """
    points=np.asarray(positions)
    loop_vertex=np.asarray(loop_vertex,dtype=np.int64)
    loop_next=np.asarray(loop_next,dtype=np.int64)
    normals=np.asarray(normals,dtype=float)
    if len(loop_vertex)<6 or normals.shape!=(len(loop_vertex),3) or not len(points):
        return np.empty((0,2),np.int64)
    if not np.isfinite(points).all() or not np.isfinite(normals).all():
        return np.empty((0,2),np.int64)
    key=np.unique(np.rint(points/WELD).astype(np.int64),axis=0,return_inverse=True)[1].reshape(-1)
    a,b=key[loop_vertex],key[loop_vertex[loop_next]]
    low,high=np.minimum(a,b),np.maximum(a,b)
    order=np.lexsort((high,low))
    # Group all coincident geometric edge incidences, independent of UV/vertex splits.
    group_start=np.r_[0,1+np.flatnonzero((low[order][1:]!=low[order][:-1])|(high[order][1:]!=high[order][:-1]))]
    start=group_start[np.diff(np.r_[group_start,len(order)])==2]
    i,j=order[start],order[start+1]
    faces=np.asarray(faces)
    good=(low[i]!=high[i])&(faces[i]!=faces[j])
    i,j=i[good],j[good]
    # Compare normal at the same geometric endpoint even when face winding is opposite.
    nlen=np.linalg.norm(normals,axis=1)
    nn=normals/np.maximum(nlen,1e-12)[:,None]
    good=(nlen[i]>.5)&(nlen[j]>.5)&(nlen[loop_next[i]]>.5)&(nlen[loop_next[j]]>.5)
    eq=(a[i]==a[j])
    jfirst=np.where(eq,j,loop_next[j]);jsecond=np.where(eq,loop_next[j],j)
    d0=np.einsum("ij,ij->i",nn[i],nn[jfirst])
    d1=np.einsum("ij,ij->i",nn[loop_next[i]],nn[jsecond])
    # One authored hard endpoint is enough to retain the edge group; Blender edges
    # carry the sharpness, not a face-average or a position-wide smoothing mask.
    same_edge=good&((d0<HARD_DOT)|(d1<HARD_DOT))
    return np.column_stack((i[same_edge],j[same_edge]))


def mark_authored_creases(mesh):
    """Before Blender's BMesh weld, tag both edges of every authored shading seam.

    Setting sharp on both duplicate edges keeps the discontinuity when remove_doubles
    merges their topology. Existing authored sharp/flat faces and material/UV splits
    stay as they are. The mesh is otherwise untouched.
    """
    if not mesh.has_custom_normals or len(mesh.loops)<6:
        return 0
    n=len(mesh.loops)
    p=np.empty(len(mesh.vertices)*3,np.float32);mesh.vertices.foreach_get("co",p)
    normals=np.empty(n*3,np.float32);mesh.corner_normals.foreach_get("vector",normals)
    vi=np.empty(n,np.int32);mesh.loops.foreach_get("vertex_index",vi)
    ei=np.empty(n,np.int32);mesh.loops.foreach_get("edge_index",ei)
    starts=np.empty(len(mesh.polygons),np.int32);counts=np.empty_like(starts)
    mesh.polygons.foreach_get("loop_start",starts);mesh.polygons.foreach_get("loop_total",counts)
    nxt=np.arange(1,n+1);nxt[starts+counts-1]=starts
    pairs=crease_pairs(p.reshape(-1,3),vi,nxt,normals.reshape(-1,3),np.repeat(np.arange(len(counts)),counts))
    for i in np.unique(ei[pairs.ravel()]):
        mesh.edges[int(i)].use_edge_sharp=True
    if len(pairs):mesh.update()
    return len(pairs)


def source_has_creases(v):
    """A scoped build-migration signal from actual raw indexed geometry and authored normals.
    No semantic bone/mesh names, thresholds in metres/part files, or normal map guesses.
    Source triangle fans/strips still receive the Blender-side treatment when converted.
    """
    for mi in v.mesh_nodes:
        pp,nn,tt,offset=[],[],[],0
        for p in v.js["meshes"][mi]["primitives"]:
            at=p.get("attributes",{})
            if p.get("mode",4)!=4 or "POSITION" not in at or "NORMAL" not in at:continue
            P,N=v.accessor(at["POSITION"]),v.accessor(at["NORMAL"])
            ids=(v.accessor(p["indices"]).ravel().astype(np.int64) if "indices" in p else np.arange(len(P)))
            if len(ids)%3 or not len(ids):continue
            pp.append(P);nn.append(N);tt.append(ids+offset);offset+=len(P)
        if not tt:continue
        T=np.concatenate(tt);n=len(T)
        if len(crease_pairs(np.concatenate(pp),T,np.arange(n).reshape(-1,3)[:,[1,2,0]].ravel(),
                            np.concatenate(nn)[T],np.repeat(np.arange(n//3),3))):
            return True
    return False
