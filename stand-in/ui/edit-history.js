// Session-only avatar edit stack. The caller owns applying patches and saving them;
// this module never fetches, changes the game, or touches the DOM.
const clone = v => structuredClone(v);
function canonical(v) {
  if (Array.isArray(v)) return v.map(canonical);
  if (v && typeof v==='object') return Object.fromEntries(Object.keys(v).sort().map(k=>[k,canonical(v[k])]));
  return v;
}
export const equalEdit = (a,b) => JSON.stringify(canonical(a))===JSON.stringify(canonical(b));

export class EditHistory {
  constructor(limit=80,avatars=12,keyboardMs=550) {
    this.limit=limit;this.avatars=avatars;this.keyboardMs=keyboardMs;this.records=new Map();
  }
  entry(id) { return this.records.get(id); }
  reset(id,values) {
    this.records.delete(id);this.records.set(id,{current:clone(values),undo:[],redo:[],revision:0,barrier:0});
    while(this.records.size>this.avatars)this.records.delete(this.records.keys().next().value);
    return this.records.get(id);
  }
  forget(id){this.records.delete(id);}
  // Settings are re-read on avatar selection. If they changed elsewhere, do not replay stale edits.
  rebase(id,values,force=false) {
    const r=this.entry(id);
    if(!r||force||Object.entries(values).some(([k,v])=>!equalEdit(r.current[k],v))) {
      this.reset(id,values);return !!r;
    }
    this.records.delete(id);this.records.set(id,r);return false;
  }
  barrier(id) { const r=this.entry(id);if(r)r.barrier++; }
  revision(id){return this.entry(id)?.revision??-1;}
  peek(id,direction) { return this.entry(id)?.[direction]?.at(-1)||null; }
  record(id,patch,meta={},seed={}) {
    const r=this.entry(id)||this.reset(id,seed);
    const before={},after={};
    for(const [k,v] of Object.entries(patch)) {
      if(v===undefined)continue;
      if(!(k in r.current))r.current[k]=clone(seed[k]);
      if(equalEdit(r.current[k],v))continue;
      before[k]=clone(r.current[k]);after[k]=clone(v);r.current[k]=clone(v);
    }
    if(!Object.keys(after).length)return false;
    r.revision++;r.redo.length=0;
    const time=Number.isFinite(meta.time)?meta.time:Date.now(), group=meta.group||null;
    const last=r.undo.at(-1);
    if(group&&last?.group===group&&last.barrier===r.barrier&&(meta.pointer||time-last.time<=this.keyboardMs)) {
      for(const k of Object.keys(after)) {
        if(!(k in last.before))last.before[k]=before[k];
        last.after[k]=after[k];
        if(equalEdit(last.before[k],last.after[k])) {delete last.before[k];delete last.after[k];}
      }
      last.time=time;
      if(!Object.keys(last.after).length)r.undo.pop();
    } else {
      r.undo.push({before,after,label:meta.label||'avatar edit',group,time,barrier:r.barrier});
      if(r.undo.length>this.limit)r.undo.shift();
    }
    return true;
  }
  move(id,direction) {
    const r=this.entry(id);if(!r||!['undo','redo'].includes(direction))return null;
    const e=r[direction].pop();if(!e)return null;
    const patch=clone(e[direction==='undo'?'before':'after']);
    for(const [k,v] of Object.entries(patch))r.current[k]=clone(v);
    r[direction==='undo'?'redo':'undo'].push(e);r.revision++;r.barrier++;
    return {patch,label:e.label};
  }
  // A current server response may normalize values. Never keep an undo stack that
  // describes a different saved state. Preview-only values are retained when equal.
  reconcile(id,patch) {
    const r=this.entry(id);if(!r)return false;
    if(Object.entries(patch).every(([k,v])=>equalEdit(r.current[k],v)))return false;
    this.reset(id,{...r.current,...clone(patch)});return true;
  }
}
