/* Studio-only controls. No preview change performs a gameplay or library write. */
(function(root){
  'use strict';
  const clamp=(v,lo,hi,def=0)=>Number.isFinite(+v)?Math.min(hi,Math.max(lo,+v)):def;
  const copy=v=>structuredClone(v);
  const same=(x,y)=>x===y||JSON.stringify(sorted(x))===JSON.stringify(sorted(y));
  function sorted(v){return Array.isArray(v)?v.map(sorted):v&&typeof v==='object'?Object.fromEntries(Object.keys(v).sort().map(k=>[k,sorted(v[k])])):v;}
  function mount({get,call,ask,toast,neutral,info,bindRangeHistory,rangeMeta,record,recordGameplay,onRigSaved,showGameplay}){
    const el=id=>document.getElementById(id);
    if(!el('motionLab')||!el('gameplayLab'))return null;
    const gpPanel=el('gameplayLab'),rigPanel=el('rigLab'),weather=el('environmentLab'),motion=el('motionLab');
    const gpStatus=el('gpStatus'),rigStatus=el('rigStatus');
    let context='',gen=0,gpReq=0,rigReq=0,clip='idle',speed=1,playing=false,env={wetness:0,wind:0},sc=null;
    let gp=null,gpDraft={},gpBusy=false,rig=null,rigDraft=null,rigBusy=false,rigRole='',poseRole='',rigMode='bones';
    const auditions=new Map(),drafts=new Map(),rigDrafts=new Map();
    const key=()=>{const a=get().a;return a?a.id+'|'+a.settings.target:'';};
    const cur=(k,n)=>k&&key()===k&&context===k&&gen===n;
    const btn=(text,fn,cls='')=>{const b=mk('button',text);b.type='button';if(cls)b.className=cls;b.onclick=fn;return b;};
    function mk(tag,text,cls){const i=document.createElement(tag);if(text!==undefined)i.textContent=text;if(cls)i.className=cls;return i;}
    const status=(e,t)=>{if(e.textContent!==t)e.textContent=t;};
    function hold(){if(gp)drafts.set(context,{revision:gp.revision,values:copy(gpDraft)});if(rig&&rigDraft)rigDrafts.set(get().a?.id||context.split('|')[0],{revision:rig.revision,values:copy(rigDraft)});}
    function leave(){
      if(context){if(gp)drafts.set(context,{revision:gp.revision,values:copy(gpDraft)});if(rig&&rigDraft)rigDrafts.set(context.split('|')[0],{revision:rig.revision,values:copy(rigDraft)});}
      leavePreview();gen++;gpReq++;rigReq++;context='';gp=null;gpDraft={};gpBusy=false;rig=null;rigDraft=null;rigBusy=false;
      rigRole='';poseRole='';speed=1;el('motionSpeed').value='1';el('motionSpeedOut').value='1×';
      el('gpControls').replaceChildren();el('gpAdvancedControls').replaceChildren();el('rigBody').replaceChildren();syncActions();
    }
    function leavePreview(){stopMotion();const {stage,a}=get();if(a && sc)stage.environmentDraft?.({wetness:0,wind:0},info(),a.settings.chains,a.settings.options);sc=null;}
    const active=()=>clip!=='idle';
    function stopMotion(){
      if(active()){const s=get().stage;if(s.clearMotionDraft)s.clearMotionDraft();else s.motionDraft?.('idle',{playing:false,speed:1});}
      clip='idle';playing=false;drawMotion();
    }
    function drawMotion(){
      const {a,ready,stage,source,webgl}=get(),caps=(ready&&motion.open)?stage.motionCapabilities?.():null;
      for(const b of el('labClips').querySelectorAll('[data-clip]')){const k=b.dataset.clip;b.disabled=!caps?.clips?.[k];b.setAttribute('aria-pressed',String(k===clip));}
      el('labFull').disabled=!ready||typeof stage.fullAvatarView!=='function';
      el('labPause').disabled=!ready||!active();el('labPause').textContent=playing?'Pause':'Play';
      el('motionSpeed').disabled=!ready||!active();
      status(el('labMotionStatus'),!a?'Open an avatar to try its rig.':!webgl?'3D preview is unavailable in this window.':!source?'Switch to Original + edits for these samples.':!ready?'Loading source rig.':!motion.open?'':!caps?.source?'No supported source rig is available.':active()?(playing?'Playing ':'Paused on ')+clip+'. This is a source-rig test, not game footage.'+(info()?.found?.wings==='wrist'?' A separate wrist-wing rig may stay spread here; this preview does not simulate converted cloth.':''):(caps.reason||'Choose an available pose. Unmapped movements are disabled.'));
    }
    for(const b of el('labClips').querySelectorAll('[data-clip]'))b.onclick=()=>{
      const {ready,stage}=get();if(b.disabled||!ready||!motion.open)return;
      const k=b.dataset.clip;if(k==='idle'){stopMotion();return;}
      if(!stage.motionCapabilities?.()?.clips?.[k])return;
      neutral();const ok=stage.motionDraft?.(k,{playing:true,speed});if(!ok){drawMotion();return;}
      clip=k;playing=true;drawMotion();
    };
    el('labPause').onclick=()=>{const {ready,stage}=get();if(!ready||!motion.open||!active())return;
      playing=!stage.isMotionPlaying?.();stage.setMotionPlaying?.(playing);drawMotion();};
    el('motionSpeed').oninput=e=>{speed=clamp(e.target.value,.25,2,1);el('motionSpeedOut').value=speed+'×';if(get().ready&&active())get().stage.setMotionSpeed?.(speed);};
    el('labFull').onclick=()=>{if(get().ready)get().stage.fullAvatarView?.();};
    motion.ontoggle=()=>{if(!motion.open)stopMotion();drawMotion();};
    function drawEnvironment(apply){
      const {a,ready,stage,webgl,source}=get(),enable=!!a&&ready&&weather.open&&typeof stage.environmentDraft==='function';
      if(enable&&(apply||!sc))sc=stage.environmentDraft(env,info(),a.settings.chains,a.settings.options)||null;
      else if(!enable)sc=null;
      const wet=!!sc?.wet,wind=!!sc?.wind,w=el('labWet'),g=el('labBreeze');
      w.disabled=!enable||!wet;g.disabled=!enable||!wind;
      const pct=(x)=>Math.round(x*100)+'%';w.value=String(Math.round(env.wetness*100));el('wetOut').value=pct(env.wetness);w.setAttribute('aria-valuetext',pct(env.wetness)+' wet');
      g.value=String(Math.round(env.wind*100));el('breezeOut').value=pct(env.wind);g.setAttribute('aria-valuetext',pct(env.wind)+' breeze');
      el('labDry').disabled=!enable||(!env.wetness&&!env.wind);
      status(el('labWeatherStatus'),!webgl?'3D preview is unavailable.':!source?'Switch to Original + edits for a weather preview.':!ready?'Loading source.':!weather.open?'':[
        wet?'Wetness changes the surface highlights in this preview.':'No supported surface to preview.',
        wind?'Breeze moves '+(Number.isSafeInteger(sc?.joints)?sc.joints+' matched joints.':'the matched spring chain.'):'No supported spring chain for wind.',
        'Use Gameplay preset separately to affect the game.'
      ].join(' '));
    }
    function setEnv(values,meta){const a=get().a;if(!a)return;const before=copy(env);env={wetness:clamp(values.wetness,0,1),wind:clamp(values.wind,0,1.5)};auditions.set(a.id,copy(env));drawEnvironment(true);if(meta&&!same(before,env))record(before,copy(env),meta);}
    for(const [id,k,label] of [['labWet','wetness','wet surface preview'],['labBreeze','wind','breeze preview']]){
      const i=el(id);bindRangeHistory(i,'lab:'+k);
      i.oninput=()=>{if(!i.disabled&&get().ready&&weather.open)setEnv({...env,[k]:+i.value/100},rangeMeta('lab:'+k,label));};
    }
    el('labDry').onclick=()=>setEnv({wind:0,wetness:0},{label:'reset weather preview'});
    weather.ontoggle=()=>{const {stage,a,ready}=get();if(!weather.open&&a&&ready&&sc)stage.environmentDraft?.({wetness:0,wind:0},info(),a.settings.chains,a.settings.options);sc=null;drawEnvironment(true);};
    function sync(apply=false){
      const k=key();
      if(k!==context){leave();context=k;if(k){const a=get().a;env=copy(auditions.get(a.id)||{wetness:0,wind:0});status(el('gpTarget'),a.name+' · '+(a.settings.target==='lucia'?'Lucia':'Jason')+' · Save here, then apply to game.');
        if(gpPanel.open)void loadGP();if(rigPanel.open)void loadRig();}}
      drawMotion();drawEnvironment(apply);syncActions();
    }
    function syncActions(){
      const {blocked}=get(),rt=gp?.runtime,dirty=gp&&!same(gp.values,gpDraft),busy=gpBusy||blocked||key()!==context;
      el('gpSave').disabled=!gp||busy||!dirty;
      el('gpAudition').disabled=!gp||busy||!get().ready||!gp.controls?.some(c=>['wetness_strength','wind_strength','wind_enabled'].includes(c.key));
      el('gpApply').disabled=!gp||busy||!!dirty||!Object.keys(gp.values||{}).length||!rt?.canApply||!!rt?.blocked;
      el('gpRevert').disabled=!gp||busy||!!dirty||!rt?.canRevert||!!rt?.blocked;
      el('gpReload').disabled=gpBusy||!key();el('rigReload').disabled=rigBusy||!key();
      const rbusy=rigBusy||blocked||key()!==context;
      el('rigBody').inert=rbusy;el('gpControls').inert=busy;el('gpAdvancedControls').inert=busy;el('gpRecommended').disabled=!gp||busy||same(gpDraft,gp.recommended);el('gpInheritAll').disabled=!gp||busy||!Object.keys(gpDraft).length;rigPanel.setAttribute('aria-busy',String(rigBusy));gpPanel.setAttribute('aria-busy',String(gpBusy));
      el('rigSave').disabled=!rig||rbusy||same(rig.overrides,rigDraft);
      el('rigReset').disabled=!rig||rbusy||(!Object.keys(rig.overrides?.bones||{}).length&&!Object.keys(rig.overrides?.poses||{}).length);
    }
    function clearGP(text){gp=null;gpDraft={};el('gpControls').replaceChildren();el('gpAdvancedControls').replaceChildren();status(gpStatus,text);syncActions();}
    async function loadGP(force=false){
      const k=key(),n=gen,i=++gpReq,a=get().a;if(!k||k!==context||!gpPanel.open)return;
      if(force&&gp&&!same(gpDraft,gp.values)&&!await ask('Discard unsaved preset edits?','The saved library preset and game will not change.','Reload saved preset'))return;
      if(!cur(k,n)||!gpPanel.open||i!==gpReq)return;
      if(force)drafts.delete(k);clearGP('Reading this avatar’s saved preset.');gpBusy=true;syncActions();
      try{const data=await call('/api/avatar/'+encodeURIComponent(a.id)+'/gameplay?target='+encodeURIComponent(a.settings.target));
        if(cur(k,n)&&i===gpReq){gp=data;const d=drafts.get(k);gpDraft=copy(d&&d.revision===gp.revision?d.values:gp.values||{});drawGP();}}
      catch(e){if(cur(k,n)&&i===gpReq)clearGP(e.message);}
      finally{if(cur(k,n)&&i===gpReq){gpBusy=false;syncActions();}}
    }
    const percent=n=>Math.round(Number(n)*100)+'%';
    const effective=c=>Object.hasOwn(gpDraft,c.key)?gpDraft[c.key]:c.inherited??c.default;
    const effectiveKey=k=>{const c=gp?.controls?.find(x=>x.key===k);return c?effective(c):null;};
    function profileLabel(){
      if(!gp)return;
      const recommended=same(gpDraft,gp.recommended||{}),inherit=!Object.keys(gpDraft).length;
      status(el('gpProfileLabel'),recommended?'Recommended profile':inherit?'Inherit game settings':'Custom profile');
      status(el('gpProfileHint'),recommended?'Supported effects on by default.':inherit?'Keeps your existing game-wide values.':'Your saved and draft choices for this avatar.');
      el('gpRecommendedCard').classList.toggle('recommended',recommended);
    }
    function draftChange(next,meta={},redraw=true){
      if(!gp||gpBusy||same(gpDraft,next))return;
      const before=copy(gpDraft);gpDraft=copy(next);
      recordGameplay?.(gp.target,before,copy(gpDraft),meta);
      if(redraw)drawGP();else{profileLabel();syncActions();}
    }
    function notMapped(k){
      const a=get().a,f=a?.info?.found,chains=a?.info?.chains;if(!f)return '';
      const kinds=['tail','ears','hair','whiskers','wings'];
      const hasKind=kind=>Array.isArray(chains)&&chains.some(c=>(a.settings.chains?.[c.id]?.as||kinds[c.kind])===kind && (c.how!=='none'||a.settings.chains?.[c.id]?.as));
      if(k==='native_mood_ear_gain'&&Array.isArray(chains)&&!hasKind('ears'))return 'No mapped ears';
      if(k==='native_mood_tail_gain'&&Array.isArray(chains)&&!hasKind('tail'))return 'No mapped tail';
      if(k==='wind_strength'&&Array.isArray(chains)&&!chains.some(c=>c.how!=='none'||a.settings.chains?.[c.id]?.as)&&!a.swing_from)return 'No mapped springs';
      if(k==='native_face_gain'&&Array.isArray(f.face)&&!f.face.length&&!f.native_alias_face)return 'No mapped face shapes';
      if(k==='native_face_mouth'&&f.jaw==='none'&&!f.viseme_jaw&&!(f.face||[]).some(k=>/^vis/i.test(k)))return 'No mapped mouth';
      if(k==='native_viseme_mix'&&Array.isArray(f.face)&&!f.face.some(k=>/^vis/i.test(k)))return 'No authored mouth channels';
      return '';
    }
    function drawGP(){
      if(!gp)return;
      const rootEl=el('gpControls'),advanced=el('gpAdvancedControls'),rt=gp.runtime||{};
      const groups=[
        ['Secondary motion','Springs, ears and tail',['wind_strength','native_mood_ear_gain','native_mood_tail_gain']],
        ['Weather','Prepared model surfaces',['wetness_strength']],
        ['Expressions & voice','Recognized face shapes',['native_face_gain','native_face_mouth','native_viseme_mix']]
      ],labels={wind_strength:'Wind response',native_mood_ear_gain:'Ear reactions',native_mood_tail_gain:'Tail reactions',wetness_strength:'Wet appearance',native_face_gain:'Face expressions',native_face_mouth:'Mouth movement',native_viseme_mix:'Authored blend'};
      const controls=gp.controls||[],drawn=[];
      for(const [title,sub,keys] of groups){
        const card=mk('section',undefined,'gp-group'),head=mk('div',undefined,'gp-group-head'),left=mk('div'),pill=mk('span',undefined,'gp-chip');left.append(mk('strong',title),mk('small',sub));head.append(left,pill);card.append(head);
        const on=title==='Secondary motion'?!!effectiveKey('wind_enabled')||effectiveKey('native_mood_ear_gain')>0||effectiveKey('native_mood_tail_gain')>0:keys.some(k=>effectiveKey(k)>0);
        pill.textContent=on?'On':'Off';pill.classList.toggle('off',!on);
        for(const k of keys){
          const c=controls.find(x=>x.key===k);if(!c)continue;
          const v=effective(c),id='gp-'+k,i=mk('input'),row=mk('label',undefined,'gp-range'),label=mk('span',labels[k]||c.label),o=mk('output',percent(v));row.htmlFor=id;i.id=id;i.dataset.gp=k;i.title=c.hint||'';
          Object.assign(i,{type:'range',min:c.min,max:c.max,step:c.step||.05,value:v});
          const unmapped=notMapped(k);i.disabled=!!unmapped||(k==='wind_strength'&&!effectiveKey('wind_enabled'));
          i.setAttribute('aria-valuetext',percent(v));i.style.setProperty('--gp-fill',(100*(v-c.min)/(c.max-c.min))+'%');
          if(unmapped){label.append(mk('small',unmapped,'gp-inherit-tag'));i.title=unmapped+'; keep source mapping choices in Rig & parts.';}
          else if(i.disabled){label.textContent='Wind response (off)';i.title='Enable wind under Advanced options.';}
          if(!Object.hasOwn(gpDraft,k))label.append(mk('small','Inherited','gp-inherit-tag'));
          bindRangeHistory(i,'gp:'+gp.target+':'+k);
          i.oninput=()=>{if(i.disabled||gpBusy)return;const x=clamp(i.value,c.min,c.max,c.default);o.value=percent(x);i.setAttribute('aria-valuetext',percent(x));i.style.setProperty('--gp-fill',(100*(x-c.min)/(c.max-c.min))+'%');label.querySelector('.gp-inherit-tag')?.remove();
            draftChange({...gpDraft,[k]:x},rangeMeta('gp:'+gp.target+':'+k,labels[k]||c.label),false);showGameplay?.(k,x);
            pill.textContent=Object.entries(gpDraft).some(([key,val])=>keys.includes(key)&&Number(val)>0)||keys.some(key=>effectiveKey(key)>0)?'On':'Off';
          };
          row.append(label,i,o);card.append(row);
        }
        if(title==='Weather'&&rt.compatible&&rt.file&&rt.capabilities?.wetness===false)card.append(mk('small','Current installed model needs prepared wet surfaces.','gp-note'));
        drawn.push(card);
      }
      // Two booleans are presented once, here as status; the actual controls live in Advanced.
      const adaptive=mk('div',undefined,'gp-adaptive');adaptive.append(mk('span','Adaptive secondary motion'),mk('b',effectiveKey('adaptive_secondary')?'On':'Off'));drawn.push(adaptive);
      rootEl.replaceChildren(...drawn);
      advanced.replaceChildren();
      for(const c of controls){
        const k=c.key,has=Object.hasOwn(gpDraft,k),v=effective(c),row=mk('label',undefined,'gp-advanced-row'),name=mk('span',labels[k]||c.label),sel=mk('select');sel.setAttribute('aria-label',(labels[k]||c.label)+' mode');sel.dataset.gpMode=k;
        if(c.kind==='boolean'){
          for(const [value,text] of [['inherit','Inherit game'],['on','On'],['off','Off']]){const opt=mk('option',text);opt.value=value;sel.append(opt);}
          sel.value=has?(v?'on':'off'):'inherit';
        }else{
          for(const [value,text] of [['inherit','Inherit game'],['recommended','Recommended'],['custom','Custom strength'],['off','Off']]){const opt=mk('option',text);opt.value=value;sel.append(opt);}
          sel.value=!has?'inherit':v===0?'off':v===gp.recommended?.[k]?'recommended':'custom';
        }
        sel.onchange=()=>{const next={...gpDraft};if(sel.value==='inherit')delete next[k];else if(sel.value==='off')next[k]=c.kind==='boolean'?false:0;else if(sel.value==='on')next[k]=true;else if(sel.value==='recommended')next[k]=gp.recommended?.[k]??c.default;else next[k]=v;
          draftChange(next,{label:'gameplay '+c.label});advanced.querySelector('[data-gp-mode="'+CSS.escape(k)+'"]')?.focus({preventScroll:true});};
        row.append(name,sel);advanced.append(row);
      }
      const bits=[];
      if(rt.blocked)bits.push(rt.blocked);
      else if(rt.reason)bits.push(rt.reason);
      if(rt.active?.owned)bits.push(rt.active.matches?'Saved profile is applied.':'A previous profile is applied.');
      status(gpStatus,bits.join(' ')||'Changes stay in the library until you select Apply to game.');
      profileLabel();syncActions();
    }
    el('gpRecommended').onclick=()=>{if(gp)draftChange(gp.recommended||{},{label:'recommended gameplay profile'});};
    el('gpInheritAll').onclick=()=>draftChange({},{label:'inherit gameplay settings'});
    function restoreGameplay(role,values){
      const k=get().a?.id+'|'+role;
      if(gp&&key()===k&&gp.target===role){gpDraft=copy(values);drawGP();}
      else {const d=drafts.get(k);if(d)drafts.set(k,{revision:d.revision,values:copy(values)});}
    }
    async function gpWrite(action){
      const a=get().a,k=key(),n=gen,rt=gp?.runtime;if(!a||!gp||!cur(k,n)||gpBusy||el({save:'gpSave',apply:'gpApply',revert:'gpRevert'}[action]).disabled)return;
      const target=a.settings.target,revision=gp.revision,runtimeRevision=rt?.revision,isManual=rt?.assignment==='manual',file=rt?.file;
      gpBusy=true;syncActions();
      try{
        if(action!=='save'){
          const role=target==='lucia'?'Lucia':'Jason';
          const ok=await ask(action==='apply'?'Apply this preset to '+role+'?':'Remove this game preset?',
            (isManual?'This is a manually assigned model. Confirm that '+file+' is the intended avatar. ':'')+
            (action==='apply'?'This writes settings for this exact role and model on the next game launch. It does not replace the avatar.':'Restores inheritance for this exact role and model. Other avatars are unchanged.'),
            action==='apply'?(isManual?'Apply to '+file:'Apply to '+role):'Remove override');
          if(!ok||!cur(k,n)||!gpPanel.open||gp.revision!==revision)return;
        }
        const body=action==='save'?{action,target,revision,values:copy(gpDraft)}:{action,target,revision,runtimeRevision,...(isManual&&file?{confirmFile:file}:{})};
        const v=await call('/api/avatar/'+encodeURIComponent(a.id)+'/gameplay',body);
        if(!cur(k,n))return;gp=v;gpDraft=copy(v.values||{});drafts.delete(k);drawGP();status(gpStatus,(action==='save'?'Preset saved to the library. Game unchanged.':action==='apply'?'Game preset applied for the next launch.':'Game override removed for the next launch.')+(v.backup?' Backup: '+v.backup:''));
      }catch(e){if(cur(k,n))status(gpStatus,e.message+' Reload to check its current state.');}
      finally{if(cur(k,n)){gpBusy=false;syncActions();}}
    }
    gpPanel.ontoggle=()=>{if(gpPanel.open&&!gp&&!gpBusy)void loadGP();};
    el('gpReload').onclick=()=>void loadGP(true);
    el('gpAudition').onclick=()=>{
      if(!gp||el('gpAudition').disabled)return;
      const value=k=>{const c=gp.controls.find(x=>x.key===k);return Object.hasOwn(gpDraft,k)?gpDraft[k]:c?.inherited??c?.default;};
      weather.open=true;setEnv({wetness:value('wetness_strength')||0,wind:value('wind_enabled')?value('wind_strength')||0:0},{label:'audition weather preset'});
      weather.scrollIntoView({block:'nearest'});status(gpStatus,'Showing a source preview of the preset at full exposure. Nothing was saved or applied.');
    };
    for(const [id,action] of [['gpSave','save'],['gpApply','apply'],['gpRevert','revert']])el(id).onclick=()=>void gpWrite(action);

    function clearRig(text){rig=null;rigDraft=null;el('rigBody').replaceChildren();status(rigStatus,text);syncActions();}
    async function loadRig(force=false){
      const a=get().a,k=key(),n=gen,i=++rigReq;if(!a||!k||k!==context||!rigPanel.open)return;
      if(force&&rig&&rigDraft&&!same(rigDraft,rig.overrides)&&!await ask('Discard unsaved mapping edits?','The saved mapping and your source VRM will not change.','Reload mapping'))return;
      if(!cur(k,n)||i!==rigReq||!rigPanel.open)return;
      if(force)rigDrafts.delete(a.id);clearRig('Reading this avatar’s source rig.');rigBusy=true;syncActions();
      try{const v=await call('/api/avatar/'+encodeURIComponent(a.id)+'/rig');if(cur(k,n)&&i===rigReq){
        if(!v||!v.source_sha256||!Array.isArray(v.roles)||!Array.isArray(v.joints))throw Error('No usable rig report for this source.');
        rig=v;const d=rigDrafts.get(a.id);rigDraft=copy(d&&d.revision===rig.revision?d.values:rig.overrides||{bones:{},poses:{}});drawRig();}}
      catch(e){if(cur(k,n)&&i===rigReq)clearRig(e.message);}
      finally{if(cur(k,n)&&i===rigReq){rigBusy=false;syncActions();}}
    }
    const nick=s=>String(s).replaceAll('_',' ').replace(/([a-z])([A-Z])/g,'$1 $2');
    const mkopt=(value,label)=>{const o=mk('option',label);o.value=String(value);return o;};
    function selectField(name,items,choice,change){const wrap=mk('label',undefined,'lab-select'),s=mk('select');s.setAttribute('aria-label',name);wrap.append(mk('span',name,'lab-label'),s);
      for(const [v,t] of items)s.append(mkopt(v,t));if(choice!=null)s.value=String(choice);s.onchange=()=>change(s.value);return wrap;}
    function searchField(name,choices,initial,onchoose,empty='Choose a source item'){
      const box=mk('div',undefined,'lab-row'),search=mk('input'),s=mk('select');
      search.type='search';search.placeholder='Filter by name or number';search.setAttribute('aria-label','Filter '+name);s.setAttribute('aria-label',name);
      const hint=mk('small','','small');const draw=()=>{
        const q=search.value.toLocaleLowerCase().trim(),match=choices.filter(c=>!q||c[1].toLocaleLowerCase().includes(q)),top=match.slice(0,200);
        if(initial!=null&&!top.some(x=>x[0]===initial)){const found=choices.find(x=>x[0]===initial);if(found)top.unshift(found);}
        s.replaceChildren(mkopt('',empty),...top.map(c=>mkopt(c[0],c[1])));s.value=initial??'';
        hint.textContent=match.length>200?'Showing the first 200 of '+match.length+'. Type a more specific name or number.':match.length+' matching item'+(match.length===1?'':'s')+'.';
      };search.oninput=draw;s.onchange=()=>{initial=s.value;onchoose(s.value);};draw();box.append(mk('span',name,'lab-label'),search,s,hint);return box;
    }
    function drawRig(){
      if(!rig||!rigDraft)return;const box=el('rigBody');box.replaceChildren();
      const bones=rig.roles||[],poses=rig.poses||[],chains=rig.chains||[],targets=rig.targets||[];
      const summary=mk('p',bones.filter(r=>Number.isInteger(r.node)&&r.node>=0).length+' of '+bones.length+' bone roles mapped · '+poses.filter(p=>p.bindings?.length).length+' face poses · '+chains.length+' spring chains.','small');
      box.append(summary,selectField('Review', [['bones','Body bones'],['poses','Face shapes'],['chains','Spring chains']],rigMode,v=>{rigMode=v;drawRig();}));
      if(rigMode==='bones'){
        if(!bones.length){box.append(mk('p','No selectable bone roles were found.','small'));}
        else{
          if(!bones.some(b=>b.key===rigRole))rigRole=bones.find(b=>b.required&&(b.node==null||b.node<0))?.key||bones[0].key;
          const row=bones.find(r=>r.key===rigRole);
          box.append(selectField('Bone role',bones.map(r=>[r.key,nick(r.key)+(r.required?' (required)':'')]),rigRole,v=>{rigRole=v;drawRig();}));
          box.append(mk('p','Current match: '+(row.name||'Unmapped')+'. '+(row.source||''),'small'));
          const key=row.key,present=Object.hasOwn(rigDraft.bones,key),val=present?String(rigDraft.bones[key]):'';
          box.append(searchField('Override source bone',(rig.joints||[]).filter(x=>Number.isInteger(x.node)).map(x=>[String(x.node),(x.name||'Unnamed bone')+' [#'+x.node+']'+(x.weighted===false?' · no weighted geometry':'')]),val,v=>{
            if(!v)delete rigDraft.bones[key];else rigDraft.bones[key]=Number(v);syncActions();},'Automatic / authored mapping'));
        }
      }else if(rigMode==='poses'){
        if(!poses.length){box.append(mk('p','No supported face roles were found.','small'));}
        else{
          if(!poses.some(p=>p.key===poseRole))poseRole=poses[0].key;const row=poses.find(p=>p.key===poseRole),key=row.key;
          box.append(selectField('Face pose',poses.map(p=>[p.key,nick(p.key)]),poseRole,v=>{poseRole=v;drawRig();}));
          box.append(mk('p','Current source: '+(row.source||'unmapped')+'. '+(row.scope||'')+'. '+(row.bindings||[]).map(b=>b.name||('mesh '+b.mesh+', shape '+b.target)).slice(0,12).join(', '),'small'));
          const activeBindings=Object.hasOwn(rigDraft.poses,key),group=mk('div',undefined,'lab-inset');
          if(activeBindings){
            for(const b of rigDraft.poses[key]){
              const n=targets.find(x=>x.mesh===b.mesh&&x.target===b.target),lbl=(n?.name||'Shape '+b.target)+' · '+(n?.mesh_name||'mesh '+b.mesh);
              const line=mk('div',undefined,'lab-row'),l=mk('label',lbl),s=mk('input'),out=mk('output',percent(b.weight));s.type='range';s.min=1;s.max=100;s.step=1;s.value=Math.round(b.weight*100);s.setAttribute('aria-label',lbl+' weight');
              s.oninput=()=>{b.weight=clamp(+s.value/100,.01,1);out.value=percent(b.weight);syncActions();};
              line.append(l,s,out,btn('Remove shape',()=>{const arr=rigDraft.poses[key].filter(x=>x!==b);if(arr.length)rigDraft.poses[key]=arr;else delete rigDraft.poses[key];drawRig();},'plain'));group.append(line);
            }
            group.append(btn('Use authored face mapping',()=>{delete rigDraft.poses[key];drawRig();},'plain'));
          }else{
            group.append(mk('p','Using the authored or automatically detected face shapes.','small'));
            if(row.bindings?.length)group.append(btn('Customize current shapes',()=>{rigDraft.poses[key]=row.bindings.map(b=>({mesh:b.mesh,target:b.target,weight:clamp(b.weight,.01,1,1)}));drawRig();}));
          }
          box.append(group);
          let chosen=null;
          box.append(searchField('Source face shape',targets.filter(x=>Number.isInteger(x.mesh)&&Number.isInteger(x.target)).map(x=>[x.mesh+':'+x.target,(x.name||'Unnamed shape')+' · '+(x.mesh_name||'mesh '+x.mesh)+' [#'+x.mesh+':'+x.target+']']),null,v=>{chosen=v;}));
          box.append(btn('Add shape to this pose',()=>{if(!chosen)return;
            const [mesh,target]=chosen.split(':').map(Number);if(!targets.some(t=>t.mesh===mesh&&t.target===target))return;
            let arr=rigDraft.poses[key];
            if(!arr)arr=(row.bindings||[]).map(b=>({mesh:b.mesh,target:b.target,weight:clamp(b.weight,.01,1,1)}));
            if(arr.some(b=>b.mesh===mesh&&b.target===target)){status(rigStatus,'That shape already contributes to this pose.');return;}
            rigDraft.poses[key]=[...arr,{mesh,target,weight:1}];drawRig();}));
        }
      }else{
        const list=mk('ul',undefined,'lab-list');
        for(const x of chains.slice(0,100))list.append(mk('li',(x.name||'Unnamed chain')+': '+(x.kind||'spring')+', '+(Array.isArray(x.joints)?x.joints.length:x.joints??0)+' joints. '+(x.source||'')));
        if(!list.children.length)list.append(mk('li','No spring chains were found. No chain is fabricated here.'));
        if(chains.length>100)list.append(mk('li','Showing the first 100 chains.'));
        box.append(list,mk('p','To change the role or softness of an existing chain, use Advanced settings → Movement.','small'));
      }
      if(rig.warnings?.length){const d=mk('details');d.append(mk('summary','Mapping notes ('+rig.warnings.length+')'));for(const s of rig.warnings.slice(0,30))d.append(mk('p',String(s),'small'));box.append(d);}
      status(rigStatus,'Changes affect this source’s library mapping. Convert to build a new model; nothing installs automatically.');syncActions();
    }
    async function rigWrite(reset){
      const {a}=get(),k=key(),n=gen;if(!a||!rig||!cur(k,n)||rigBusy||el(reset?'rigReset':'rigSave').disabled)return;
      const source_sha256=rig.source_sha256,revision=rig.revision,body=reset?{source_sha256,revision,reset:true}:{source_sha256,revision,...copy(rigDraft)};
      rigBusy=true;syncActions();
      try{
        if(reset&&!await ask('Remove this source’s custom mapping?','Its original VRM is untouched. This restores the automatic mapping for your next conversion.','Restore automatic mapping'))return;
        if(!cur(k,n)||!rigPanel.open)return;
        status(rigStatus,reset?'Restoring automatic mapping…':'Saving library mapping…');
        const r=await call('/api/avatar/'+encodeURIComponent(a.id)+'/rig',body);if(!cur(k,n))return;
        if(r.source_sha256!==source_sha256)throw Error('Source changed; reload the rig.');
        rig=r;rigDraft=copy(r.overrides||{bones:{},poses:{}});rigDrafts.delete(a.id);drawRig();await onRigSaved(a.id);if(cur(k,n))status(rigStatus,reset?'Automatic mapping restored. Your game and source file were not changed.':'Library mapping saved. Convert to use it; your game and source file were not changed.');
      }catch(e){if(cur(k,n))status(rigStatus,e.message+' Reload to check the saved mapping.');}
      finally{if(cur(k,n)){rigBusy=false;syncActions();}}
    }
    rigPanel.ontoggle=()=>{if(rigPanel.open&&!rig&&!rigBusy)void loadRig();};el('rigReload').onclick=()=>void loadRig(true);el('rigSave').onclick=()=>void rigWrite(false);el('rigReset').onclick=()=>void rigWrite(true);
    return {sync,syncActions,leave,leavePreview,stopMotion,motionActive:active,restoreGameplay,reloadGameplay:()=>{if(gpPanel.open&&!gpBusy)void loadGP();},restoreEnvironment:v=>{weather.open=true;setEnv(v);}};
  }
  root.StandInLabs=Object.freeze({mount});
})(globalThis);
