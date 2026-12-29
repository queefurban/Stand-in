/* Studio-only controls. No preview change performs a gameplay or library write. */
(function(root){
  'use strict';
  const clamp=(v,lo,hi,def=0)=>Number.isFinite(+v)?Math.min(hi,Math.max(lo,+v)):def;
  const copy=v=>structuredClone(v);
  const same=(x,y)=>x===y||JSON.stringify(sorted(x))===JSON.stringify(sorted(y));
  function sorted(v){return Array.isArray(v)?v.map(sorted):v&&typeof v==='object'?Object.fromEntries(Object.keys(v).sort().map(k=>[k,sorted(v[k])])):v;}
  function mount({get,call,ask,toast,neutral,info,bindRangeHistory,rangeMeta,record,onRigSaved}){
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
      el('gpControls').replaceChildren();el('rigBody').replaceChildren();syncActions();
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
      if(k!==context){leave();context=k;if(k){const a=get().a;env=copy(auditions.get(a.id)||{wetness:0,wind:0});status(el('gpTarget'),'For '+a.name+' as '+(a.settings.target==='lucia'?'Lucia':'Jason')+'. Unchecked controls inherit the game-wide value. Saving a library preset does not apply it.');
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
      el('rigBody').inert=rbusy;el('gpControls').inert=busy;rigPanel.setAttribute('aria-busy',String(rigBusy));gpPanel.setAttribute('aria-busy',String(gpBusy));
      el('rigSave').disabled=!rig||rbusy||same(rig.overrides,rigDraft);
      el('rigReset').disabled=!rig||rbusy||(!Object.keys(rig.overrides?.bones||{}).length&&!Object.keys(rig.overrides?.poses||{}).length);
    }
    function clearGP(text){gp=null;gpDraft={};el('gpControls').replaceChildren();status(gpStatus,text);syncActions();}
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
    function drawGP(){
      if(!gp)return;const rootEl=el('gpControls'),out=[],rt=gp.runtime||{};
      const weatherGroup=mk('div',undefined,'lab-group'),expressionGroup=mk('details',undefined,'lab-group'),otherGroup=mk('details',undefined,'lab-group');weatherGroup.append(mk('strong','Weather & physics'));expressionGroup.open=rootEl.querySelector('[data-group=expressions]')?.open||false;expressionGroup.dataset.group='expressions';expressionGroup.append(mk('summary','Expression intensity'));otherGroup.append(mk('summary','Other controls'));
      for(const c of gp.controls||[]){
        const has=Object.hasOwn(gpDraft,c.key),v=has?gpDraft[c.key]:c.inherited??c.default;
        const box=mk('div',undefined,'lab-row'),flag=mk('input');flag.type='checkbox';flag.checked=has;flag.dataset.override=c.key;
        const line=mk('label',undefined,'lab-flag'),title=mk('span',c.label,'lab-label');line.append(flag,title);box.append(line);
        const val=mk('div',undefined,'lab-slider'),i=mk('input'),id='gp-'+c.key;i.id=id;i.disabled=!has;i.dataset.gp=c.key;
        if(c.kind==='boolean'){i.type='checkbox';i.checked=!!v;const l=mk('label','Enabled','lab-flag');l.prepend(i);box.append(l);}
        else{const l=mk('label','Strength');l.htmlFor=id;const o=mk('output',percent(v));o.htmlFor=id;
          Object.assign(i,{type:'range',min:c.min,max:c.max,step:c.step||.05,value:v});i.setAttribute('aria-valuetext',percent(v));val.append(l,o,i);box.append(val);
          i.oninput=()=>{if(!has||gpBusy)return;const x=clamp(i.value,c.min,c.max,c.default);gpDraft[c.key]=x;o.value=percent(x);i.setAttribute('aria-valuetext',percent(x));syncActions();};
        }
        if(c.kind==='boolean')i.onchange=()=>{if(!has||gpBusy)return;gpDraft[c.key]=i.checked;syncActions();};
        flag.onchange=()=>{if(gpBusy)return;if(flag.checked)gpDraft[c.key]=v;else delete gpDraft[c.key];drawGP();rootEl.querySelector('[data-override="'+CSS.escape(c.key)+'"]')?.focus({preventScroll:true});};
        box.append(mk('small',c.hint||'', 'small'));
        (c.key.startsWith('native_')?expressionGroup:['wetness_strength','wind_strength','wind_enabled','adaptive_secondary'].includes(c.key)?weatherGroup:otherGroup).append(box);
      }
      for(const g of [weatherGroup,expressionGroup,otherGroup])if(g.children.length>1)out.push(g);
      rootEl.replaceChildren(...out);
      const bits=[];
      if(rt.reason)bits.push(rt.reason);
      if(rt.compatible&&rt.file&&rt.capabilities?.wetness===false)bits.push('The installed avatar has no verified wet surface set. Wetness will not show until a compatible conversion is installed.');
      if(rt.file)bits.push('Selected game file: '+rt.file+'.');
      if(!rt.compatible)bits.push('You can still save a preset in the library.');
      if(rt.active?.owned)bits.push(rt.active.matches?'Saved override matches the active game preset.':'A previous saved override is active.');
      status(gpStatus,bits.join(' ')||'Changes stay in this library until you explicitly apply them to a compatible mod.');syncActions();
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
    return {sync,syncActions,leave,leavePreview,stopMotion,motionActive:active,restoreEnvironment:v=>{weather.open=true;setEnv(v);}};
  }
  root.StandInLabs=Object.freeze({mount});
})(globalThis);
