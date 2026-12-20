/* Architecture viewer adapted from the sibling project at f4114f13c584f5808e41d7d26e5a7f6109a61b58 (Apache-2.0).
   Floorplan fragments: 94f81b463b7617e06d873ac71323ce71644c8399 (MIT); see floorplan-MIT.txt. */

function mountArchitecture(G, signal, saved) {
'use strict';
const $ = selector => document.querySelector(selector);
const svg = $('#svg'), vp = $('#viewport'), stage = $('#stage'), panel = $('#panel');
const NS = svg.namespaceURI;
const boardSpecs = G.map.boards;
const mobile = matchMedia('(max-width: 53rem)');
const viewLabels = new Map(G.map.views);
const kinds = ['rpc','data','call','config','import','event'];
function titleFor(kind, container=state.container) {
  const overrides=boardSpecs[container]?.kinds;
  return overrides&&Object.hasOwn(overrides,kind)?overrides[kind]:
    (Object.hasOwn(G.map.legend||{},kind)?G.map.legend[kind]:'Other connections');
}
const clamp = (value, lo, hi) => Math.max(lo, Math.min(value, hi));
const plural = (n, one) => `${n} ${one}${n === 1 ? '' : 's'}`;
const children = nodes => nodes.flat(Infinity).filter(n => n != null && n !== false);
function dom(tag, attrs = {}, ...parts) {
  const node=document.createElement(tag);
  for(const [name,value] of Object.entries(attrs))node.setAttribute(name,value);
  node.append(...children(parts));
  return node;
}
const div=(className,...content)=>dom('div',{class:className},...content);
const span=(className,...content)=>dom('span',{class:className},...content);
const button=(className,attrs,...content)=>dom('button',{type:'button',class:className,...attrs},...content);
const para=(content)=>dom('p',{class:'pd'},content);
function el(tag, attrs = {}, parent) {
  const e = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v !== undefined && v !== null) e.setAttribute(k, v);
  if (parent) parent.appendChild(e);
  return e;
}

const P = {
  ui: '<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>',
  service: '<rect x="3" y="4" width="18" height="7" rx="2"/><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M7 7.5h.01M7 16.5h.01"/>',
  worker: '<path d="M13 2 4 14h7l-1 8 9-12h-7z"/>',
  library: '<path d="M21 8 12 3 3 8v8l9 5 9-5z"/><path d="m3 8 9 5 9-5M12 13v8"/>',
  feature: '<path d="m12 3 9 5-9 5-9-5z"/><path d="m3 13 9 5 9-5"/>',
  data: '<ellipse cx="12" cy="5" rx="8" ry="3"/><path d="M4 5v14c0 1.7 3.6 3 8 3s8-1.3 8-3V5"/><path d="M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"/>',
  config: '<path d="M4 6h9M17 6h3M4 12h3M11 12h9M4 18h11M19 18h1"/><circle cx="15" cy="6" r="2"/><circle cx="9" cy="12" r="2"/><circle cx="17" cy="18" r="2"/>',
  test: '<path d="M9 3h6M10 3v6L4.5 19a1.5 1.5 0 0 0 1.3 2h12.4a1.5 1.5 0 0 0 1.3-2L14 9V3"/><path d="M7 15h10"/>',
  script: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="m7 9 3 3-3 3M13 15h4"/>',
  infra: '<path d="M7 18h10a4 4 0 0 0 .5-8 6 6 0 0 0-11.5 1.5A3.5 3.5 0 0 0 7 18z"/>',
  external: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c2.5 2.7 3.5 5.7 3.5 9s-1 6.3-3.5 9c-2.5-2.7-3.5-5.7-3.5-9s1-6.3 3.5-9z"/>',
  misc: '<circle cx="12" cy="12" r="8" stroke-dasharray="3 3"/>',
  dir: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  file: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5M10 13l-2 2 2 2M14 13l2 2-2 2"/>',
  module: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>',
  function: '<path d="M10 20c2 0 2.5-1.5 3-4l2-9c.5-2.5 1-4 3-4M8 10h8"/>',
  class: '<rect x="4" y="4" width="16" height="16" rx="3"/><path d="M14.5 9.5a3.5 3.5 0 1 0 0 5"/>',
  route: '<path d="M4 12h12M12 6l6 6-6 6"/><path d="M20 5v14"/>',
  in: '<path d="M15 3h4a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2h-4M10 17l5-5-5-5M15 12H3"/>',
  out: '<path d="M7 17 17 7M8 7h9v9"/>',
  open: '<path d="M15 3h6v6M10 14 21 3M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>',
  drill: '<path d="M9 18l6-6-6-6"/>',
  copy: '<rect x="9" y="9" width="12" height="12" rx="3"/><path d="M5 15V5a2 2 0 0 1 2-2h10"/>',
  spark: '<path d="M12 3.5 13.8 9a2 2 0 0 0 1.2 1.2l5.5 1.8-5.5 1.8a2 2 0 0 0-1.2 1.2L12 20.5 10.2 15A2 2 0 0 0 9 13.8L3.5 12 9 10.2A2 2 0 0 0 10.2 9z"/>',
  panel: '<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M15 4v16"/>',
  fit: '<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>',
  home: '<path d="m3 11 9-7 9 7"/><path d="M5 10v10h14V10"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>',
  x: '<path d="M18 6 6 18M6 6l12 12"/>',
  left: '<path d="m15 18-6-6 6-6"/>',
  right: '<path d="m9 18 6-6-6-6"/>',
};

const glyphs=new Map();
function icon(kind,small=false) {
  const key=Object.hasOwn(P,kind)?kind:'file';
  if(!glyphs.has(key)) {
    // P is the bundled, fixed Floorplan icon table. No document data becomes markup.
    const parsed=new DOMParser().parseFromString(`<svg xmlns="${NS}" viewBox="0 0 24 24">${P[key]}</svg>`,'image/svg+xml');
    glyphs.set(key,document.importNode(parsed.documentElement,true));
  }
  const svg=glyphs.get(key).cloneNode(true);
  if(small)svg.setAttribute('class','i');
  return svg;
}
const iconI=kind=>icon(kind,true);
const nodes = new Map(G.nodes.map(n => [n.id, n]));
const parentOf = new Map(), kids = new Map();
for (const n of G.nodes) {
  const ref = 'n:' + n.id, parent = n.parent ? 'n:' + n.parent : 'root';
  parentOf.set(ref, parent);
  if (!kids.has(parent)) kids.set(parent, []);
  kids.get(parent).push(ref);
}
const visibleKids = item => boardSpecs[item]?.cards || kids.get(item) || [];
const chainCache = new Map();
function chain(item) {
  if (chainCache.has(item)) return chainCache.get(item);
  const out = [item];
  let p = parentOf.get(item);
  while (p && p !== 'root') { out.push(p); p = parentOf.get(p); }
  if (item !== 'root') out.push('root');
  chainCache.set(item, out);
  return out;
}

const connEntity = id => id.replace(/^x:(in|out):/, '');
const nameOf = item => info(item).name;
function info(item) {
  if (item === 'root') return { name:G.project.name, desc:G.project.summary, kind:'library' };
  const n = nodes.get(connEntity(item).slice(2));
  return { name:n.label, desc:n.summary, kind:n.kind, n };
}
const drillable = item => visibleKids(connEntity(item)).length > 0;
const state = { container:'root', selected:null, hover:null, view:null, layout:null, flow:null, guide:false, zoom:1, base:1 };
function buildView(container) {
  const {cards,connectors,edges:refs,layers,reduced,feedback}=G.map.diagrams[container]||{cards:[],connectors:[],edges:[]};
  const edges=refs.map(([a,b,records],i)=>{
    const links=records.map(idx=>G.links[idx]);
    return {id:'e'+i,a,b,links,k:links.find(l=>l.k==='import')?.k||links[0].k};
  });
  return {container,visible:cards,connectors:connectors.map(id=>({id})),edges,layers,feedback,
    defaultEdges:layers?reduced.map(idx=>edges[idx]):edges};
}
const G_EPS = .015;
const G_CLEARANCE = 10;
const G_HAIRPIN_CLEARANCE = 24;
const G_FRAME_CLEARANCE = 28;
const G_PORT_SPACING = 14;
const gNear = (a,b) => Math.abs(a-b) <= G_EPS;
const gEqual = (a,b) => gNear(a[0],b[0]) && gNear(a[1],b[1]);
const gRange = (a,b,c,d) => Math.min(b,d)-Math.max(a,c);
const gBounds = ({x,y,w,h}) => [[x,x+w],[y,y+h]];
const gBoxOverlap = (a,b) => gRange(a.x,a.x+a.w,b.x,b.x+b.w)>G_EPS &&
  gRange(a.y,a.y+a.h,b.y,b.y+b.h)>G_EPS;
function gSegment(p,q) {
  const axis=gNear(p[1],q[1])?0:gNear(p[0],q[0])?1:-1;
  if(axis<0)return {axis};
  return {axis,on:p[1-axis],lo:Math.min(p[axis],q[axis]),hi:Math.max(p[axis],q[axis]),p,q};
}
function gSegments(wires) {
  return wires.flatMap(({id,points,color,radius=0})=>points.slice(1).map((q,i)=>({...gSegment(points[i],q),id,color,radius})));
}
function gHits(s,r,pad=0) {
  const ranges=gBounds(r), [a,b]=ranges[s.axis], [c,d]=ranges[1-s.axis];
  return gRange(s.lo,s.hi,a-pad,b+pad)>=-G_EPS && s.on>=c-pad-G_EPS && s.on<=d+pad+G_EPS;
}
function gParallel(s,t,distance=G_CLEARANCE) {
  return s.axis===t.axis && gRange(s.lo,s.hi,t.lo,t.hi)>G_EPS && Math.abs(s.on-t.on)<distance-G_EPS;
}
function gInFrame(p,r,radius=0) {
  const inset=G_FRAME_CLEARANCE+radius-G_EPS;
  return gBounds(r).every(([lo,hi],i)=>p[i]>=lo+inset&&p[i]<=hi-inset);
}
function checkGeometry({cards,labels,marks,wires,ports,gutter,frame}) {
  const problems=[], segments=gSegments(wires), box=new Map(cards.map(c=>[c.id,c]));
  if(!cards.length)return ['missing cards'];
  const range=[0,1].map(axis=>[Math.min(...cards.map(c=>gBounds(c)[axis][0]))-gutter,
    Math.max(...cards.map(c=>gBounds(c)[axis][1]))+gutter]);
  const out=p=>p.some((value,d)=>value<range[d][0]-G_EPS || value>range[d][1]+G_EPS);
  const encloses=(s,p)=>gNear(s.on,p[1-s.axis]) && p[s.axis]>=s.lo-G_EPS && p[s.axis]<=s.hi+G_EPS;
  for(const [i,card] of cards.entries())for(const next of cards.slice(i+1))
    if(gBoxOverlap(card,next))problems.push(`cards overlap: ${card.id}, ${next.id}`);
  for(const s of segments){
    if(s.axis<0){problems.push(`non-orthogonal segment: ${s.id}`);continue;}
    if(out(s.p)||out(s.q))problems.push(`gutter bounds: ${s.id}`);
    if(frame&&(!gInFrame(s.p,frame,s.radius)||!gInFrame(s.q,frame,s.radius)))problems.push(`frame clearance: ${s.id}`);
    for(const r of cards){
      const [[a,b],[c,d]]=s.axis===0?gBounds(r):gBounds(r).reverse();
      if(gHits(s,r)){
        const u=Math.max(s.lo,a),v=Math.min(s.hi,b);
        const touch=s.axis===0?[u,s.on]:[s.on,u];
        const owns=point=>ports.some(p=>p.card===r.id&&gEqual(p.p,point)&&(!p.owner||p.owner.includes(s.id)));
        if(u<v-G_EPS || ![s.p,s.q].some(p=>gEqual(p,touch)&&owns(p)))problems.push(`card contact: ${s.id}, ${r.id}`);
      }else if(gRange(s.lo,s.hi,a,b)>G_EPS && Math.min(Math.abs(s.on-c),Math.abs(s.on-d))<G_CLEARANCE-G_EPS)
        problems.push(`card clearance: ${s.id}, ${r.id}`);
    }
    for(const r of labels)if(r.owner!==s.id&&gHits(s,r))problems.push(`label crosses: ${r.id}, ${s.id}`);
    for(const r of marks)if(gHits(s,r))problems.push(`layer crosses: ${r.id}, ${s.id}`);
  }
  const orth=segments.filter(s=>s.axis>=0);
  for(const [i,s] of orth.entries())for(const t of orth.slice(i+1)){
    if(gParallel(s,t))problems.push(`parallel clearance: ${s.id}, ${t.id}`);
    else if(s.color&&s.color===t.color&&gParallel(s,t,G_HAIRPIN_CLEARANCE))
      problems.push(`hairpin clearance: ${s.id}, ${t.id}`);
  }
  for(const [i,r] of labels.entries()){
    for(const next of labels.slice(i+1))if(gBoxOverlap(r,next))problems.push(`label overlap: ${r.id}, ${next.id}`);
    for(const c of cards)if(gBoxOverlap(r,c))problems.push(`label touches card: ${r.id}, ${c.id}`);
    for(const c of marks)if(gBoxOverlap(r,c))problems.push(`label touches layer: ${r.id}, ${c.id}`);
  }
  const sides=new Map();
  for(const p of ports){
    if(out(p.p))problems.push(`gutter bounds: port ${p.card||p.side}`);
    if(frame&&!gInFrame(p.p,frame))problems.push(`frame clearance: port ${p.card||p.side}`);
    if(!p.card)continue;
    const r=box.get(p.card), axis='lr'.includes(p.side)?1:0, side='rb'.includes(p.side)?1:0;
    if(!r||!gNear(p.p[1-axis],gBounds(r)[1-axis][side])||!orth.some(s=>encloses(s,p.p)))
      problems.push(`port is detached: ${p.card}/${p.side}`);
    if(!r)continue;
    const [lo,hi]=gBounds(r)[axis], id=`${p.card}/${p.side}`;
    if(!sides.has(id))sides.set(id,{other:[],center:(lo+hi)/2});
    sides.get(id).other.push(p.p[axis]);
  }
  for(const [id,{other,center}] of sides){
    other.sort((a,b)=>a-b);
    for(let i=1;i<other.length;i++)if(other[i]-other[i-1]<G_PORT_SPACING-G_EPS)problems.push(`port spacing: ${id}`);
    if(!gNear((other[0]+other.at(-1))/2,center))problems.push(`port alignment: ${id}`);
  }
  return [...new Set(problems)];
}

function lcaContainer(a, b) {
  const cb = new Set(chain(b));
  for (const x of chain(a)) if (cb.has(x)) return (x === a || x === b) ? (parentOf.get(x) || 'root') : x;
  return 'root';
}


function makeCard(ref) {
  const {name,desc,kind,n} = info(ref), isRef = ref.startsWith('x:');
  const count = visibleKids(connEntity(ref)).length;
  const chip = isRef ? 'Related' : boardSpecs[ref]?.badge || (count ? plural(count, 'part') :
    n?.evidenceKind === 'Trace step' || state.flow ? 'Step' : n?.evidenceKind === 'Crate' ? 'Crate' : 'Source');
  return div(`map-card card n-${kind}${kind === 'external' ? ' external' : ''}`,
    div('head',dom('span',{class:'ico','aria-hidden':'true'},icon(kind)),span('title',name)),
    div('desc',desc),div('foot',span('meta',chip),
      (drillable(ref)||isRef)&&button('drill',{'aria-label':`Open ${name}`},iconI('drill'))),
    button('card-hit',{'aria-label':`Inspect ${name}`,'aria-pressed':'false'}));
}

// Card dimensions come from a real site tile at the same width, not from guessed text metrics.
function measureCards(ids,width) {
  const sample=Object.assign(document.createElement('div'),{className:'map-card-measure',inert:true});
  sample.style.width=`${width}px`;
  sample.append(...ids.map(makeCard));document.body.append(sample);
  const height=Math.max(139,...Array.from(sample.children,c=>Math.ceil(c.getBoundingClientRect().height)));
  sample.remove();return height;
}
function cardGrid(view,available) {
  const candidates=[...view.visible,...view.connectors.map(c=>c.id)];
  const compact=available<700, columns=Math.min(candidates.length||1,available<450?1:compact?2:3);
  const margin=columns===1?46:28, padY=46, gx=columns===1?50:69, gy=67, overhead=2*margin+(columns-1)*gx;
  const w=Math.floor(Math.min(226,(available-overhead)/columns)),h=measureCards(candidates,w);
  const layers=view.layers?.map(layer=>[...layer]);
  const id=boardSpecs[view.container]?.fillLayer;
  if(layers&&id&&columns===3){
    // A redundant long link can leave a free grid cell in the preceding visual band.
    const rank=layers.findIndex(l=>l.length>columns);
    if(rank>0&&layers[rank].includes(id)&&layers[rank-1].length<columns){
      layers[rank]=layers[rank].filter(key=>key!==id);layers[rank-1].push(id);
    }
  }
  const grid=layers || [compact?boardSpecs[view.container]?.mobileCards||candidates:candidates];
  const cards=[], marks=[];let row=0;
  for(const [rank,band] of grid.entries()){
    if(!band.length)continue;
    if(layers)marks.push({id:'layer:'+rank,text:String(rank+1).padStart(2,'0'),x:7,y:padY+row*(h+gy)+Math.floor(h/2)-7,w:15,h:14});
    for(let i=0;i<band.length;i+=columns){
      const batch=band.slice(i,i+columns), shift=layers?Math.floor((columns-batch.length)*(w+gx)/2):0;
      for(const [col,id] of batch.entries()) cards.push({id,rank,row,col,x:margin+shift+col*(w+gx),y:padY+row*(h+gy),w,h,width:w,height:h});
      row++;
    }
  }
  const width=overhead+columns*w,height=2*padY+row*h+Math.max(0,row-1)*gy;
  return {width,height,cards,marks,layers,columns,gutter:Math.max(gx,gy),route:makeRouter(cards,marks,width,height)};
}

const directions={l:[-1,0],r:[1,0],t:[0,-1],b:[0,1]};
function endpoint(c,side) {
  const [dx,dy]=directions[side], p=[c.x+Math.floor(c.w/2),c.y+Math.floor(c.h/2)];
  // Use an exact centre even when a measured dimension is odd.
  p[0]=dx?c.x+(dx>0?c.w:0):c.x+c.w/2;
  p[1]=dy?c.y+(dy>0?c.h:0):c.y+c.h/2;
  return {card:c.id,side,p,q:[p[0]+16*dx,p[1]+16*dy]};
}
function heap() {
  const queue=[];
  function push(item){let i=queue.push(item)-1;while(i){const p=(i-1)>>1;if(queue[p][0]<=item[0])break;queue[i]=queue[p];i=p;}queue[i]=item;}
  function pop(){const top=queue[0],end=queue.pop();if(queue.length){let i=0;while(2*i+1<queue.length){let a=2*i+1;if(a+1<queue.length&&queue[a+1][0]<queue[a][0])a++;if(queue[a][0]>=end[0])break;queue[i]=queue[a];i=a;}queue[i]=end;}return top;}
  return {push,pop,get length(){return queue.length;}};
}
function makeRouter(cards,marks,width,height) {
  const byId=new Map(cards.map(c=>[c.id,c]));
  const tips=new Map(cards.map(c=>[c.id,Object.keys(directions).map(side=>endpoint(c,side))]));
  const inset=G_FRAME_CLEARANCE+2; // Keep clearance to the painted stroke, not just its centreline.
  function coords(axis,span){
    const source=[inset,span-inset];
    for(const group of tips.values())for(const t of group)source.push(t.q[axis]);
    for(const mark of marks){const [a,b]=gBounds(mark)[axis];source.push(a-12,b+12);}
    const unique=[...new Set(source.filter(x=>x>=inset&&x<=span-inset))].sort((a,b)=>a-b), order=[];
    for(let i=1;i<unique.length;i++){
      const a=unique[i-1], b=unique[i], n=Math.ceil((b-a)/18);
      order.push(a);for(let i=1;i<n;i++)order.push(a+(b-a)*i/n);
    }
    order.push(unique.at(-1));return order;
  }
  const xs=coords(0,width),ys=coords(1,height),nx=xs.length,ny=ys.length;
  const points=ys.flatMap(y=>xs.map(x=>[x,y])), graph=points.map(()=>[]);
  const obstacles=[...cards,...marks];
  const clear=(s,skip)=>!obstacles.some(r=>r.id!==skip&&gHits(s,r,10.25));
  function connect(i,j) {
    const s=gSegment(points[i],points[j]);if(!clear(s))return;
    graph[i].push({j,s});graph[j].push({j:i,s});
  }
  points.forEach((_,i)=>{
    if(i%nx<nx-1)connect(i,i+1);
    if(i<nx*(ny-1))connect(i,i+nx);
  });
  const at=p=>{
    const y=ys.indexOf(p[1]),x=xs.indexOf(p[0]);
    return x<0||y<0?-1:y*nx+x;
  };
  const taxi=(p,q)=>Math.abs(p[0]-q[0])+Math.abs(p[1]-q[1]);
  return function route(edges, {forward=false, compact=false}={}) {
    const used=[], routes=[], cardinal=new Map();
    const palette=getComputedStyle($('#diagram'));
    const colors=new Map(kinds.map(k=>[k,palette.getPropertyValue(`--k-${k}`).trim()]));
    const muted=palette.getPropertyValue('--muted').trim(), color=kind=>colors.get(kind)??muted;
    function check(edge,s) {
      let cost=0;
      for(const t of used){
        const distance=forward||color(edge.k)===color(t.edge.k)?G_HAIRPIN_CLEARANCE:G_CLEARANCE;
        if(gParallel(s,t,distance)){
          if(!gNear(s.on,t.on)||!forward&&edge.k!==t.edge.k||
             !(edge.a===t.edge.a||edge.b===t.edge.b||edge.a===t.edge.b||edge.b===t.edge.a))return -1;
          cost+=1; // coalesce only a genuinely shared stem; prefer open space elsewhere
        }else if(s.axis!==t.axis&&gRange(s.lo,s.hi,t.on,t.on)>=-G_EPS&&
                t.lo+G_EPS<s.on&&s.on<t.hi-G_EPS)cost+=29;
      }
      return cost;
    }
    function solve(edge){
      const a=byId.get(edge.a),b=byId.get(edge.b);
      if(!a||!b)return;
      const down=forward&&a.rank<b.rank;
      function ends(card,side){
        return tips.get(card.id).filter(p=>(!side||p.side===side)&&at(p.q)>=0&&
          clear(gSegment(p.p,p.q),card.id)&&check(edge,gSegment(p.p,p.q))>=0);
      }
      const starts=ends(a,down?'b':null), endsAt=ends(b,down?'t':null);
      if(!starts.length||!endsAt.length)return;
      const direct=Math.min(...starts.flatMap(s=>endsAt.map(t=>taxi(s.q,t.q))));
      const budget=compact?Math.max(direct*1.53+45,192):Infinity;
      const toNode=new Map(endsAt.map(t=>[at(t.q),t]));
      const best=new Map(), prev=new Map(), queue=heap();
      const estimate=p=>Math.min(...endsAt.map(t=>taxi(p,t.q)));
      for(const p of starts){
        const axis='lr'.includes(p.side)?0:1, i=at(p.q), key=i*2+axis;
        const distance=16+check(edge,gSegment(p.p,p.q));
        best.set(key,distance);prev.set(key,p);queue.push([distance+estimate(p.q),distance,i,axis,16]);
      }
      let found;
      while(queue.length){
        const [,cost,i,axis,length]=queue.pop(),key=i*2+axis;
        if(cost!==best.get(key))continue;
        const target=toNode.get(i);
        if(target){found={key,target};break;}
        const p=points[i];
        for(const {j,s} of graph[i]){
          const q=points[j];if(down&&q[1]<p[1])continue;
          const l=length+(s.hi-s.lo);if(l+estimate(q)>budget)continue;
          const traffic=check(edge,s);if(traffic<0)continue;
          const next=cost+s.hi-s.lo+traffic+(axis!==s.axis?24:0),k=j*2+s.axis;
          if(next>=(best.get(k)??Infinity))continue;
          best.set(k,next);prev.set(k,key);queue.push([next+estimate(q),next,j,s.axis,l]);
        }
      }
      if(!found)return;
      const pointsBack=[], {target}=found;let key=found.key;
      while(typeof key==='number'){pointsBack.push(points[Math.floor(key/2)]);key=prev.get(key);}
      const chain=[key.p,...pointsBack.reverse(),target.p];
      const path=chain.filter((p,i)=>i===0||i===chain.length-1||gSegment(chain[i-1],p).axis!==gSegment(p,chain[i+1]).axis);
      return {edge,points:path,ports:[key,target]};
    }
    for(const edge of edges){
      const line=solve(edge);if(!line)continue;
      routes.push(line);
      used.push(...gSegments([{id:edge.id,points:line.points}]).map(s=>({...s,edge})));
      for(const port of line.ports){
        const key=`${port.card}:${port.side}`;
        if(!cardinal.has(key))cardinal.set(key,{...port,related:[]});
        cardinal.get(key).related.push(edge);
      }
    }
    return {routes,ports:[...cardinal.values()]};
  };
}

// One visible segment per coincident run, carrying only the real edges that use it.
function mergeWires(routes) {
  const channel=new Map(), groups=new Map();
  for(const {edge,points} of routes)for(const s of gSegments([{id:edge.id,points}])){
    const key=`${s.axis}:${s.on}`;
    if(!channel.has(key))channel.set(key,[]);
    channel.get(key).push({...s,edge});
  }
  for(const lane of channel.values()){
    const {axis,on}=lane[0], cuts=[...new Set(lane.flatMap(s=>[s.lo,s.hi]))].sort((a,b)=>a-b);
    for(let i=1;i<cuts.length;i++){
      const lo=cuts[i-1],hi=cuts[i];
      const members=[...new Set(lane.filter(s=>s.lo<=lo&&s.hi>=hi).map(s=>s.edge))];
      if(!members.length)continue;
      const key=members.map(e=>e.id).sort().join('/');
      if(!groups.has(key))groups.set(key,{key,members,segments:[]});
      const p=axis===0?[lo,on]:[on,lo],q=axis===0?[hi,on]:[on,hi];
      const segments=groups.get(key).segments,last=segments.at(-1);
      if(last&&last.axis===axis&&gEqual(last.q,p))segments[segments.length-1]=gSegment(last.p,q);
      else segments.push(gSegment(p,q));
    }
  }
  return [...groups.values()];
}

const measure=document.createElement('canvas').getContext('2d');
function routeLabels(res, groups, caption) {
  // Count shared corridors. Every text rectangle (including its leader) is tested
  // against real stroke sections, cards and already placed annotations.
  measure.font=`700 10px ${getComputedStyle($('#diagram')).getPropertyValue('--mono')}`;
  const slots=[...res.cards,...res.marks], lines=groups.flatMap(g=>g.segments);
  const ranked=groups.slice().sort((a,b)=>caption(b).priority-caption(a).priority);
  const labels=new Map();
  for(const g of ranked){
    const {text,count}=caption(g);if(!text)continue;
    const w=Math.ceil(measure.measureText(text).width)+(count?12:5), h=count?18:17;
    const segments=g.segments.slice().sort((a,b)=>(b.hi-b.lo)-(a.hi-a.lo));
    for(const s of segments){
      if(s.hi-s.lo<12)continue;
      for(const t of [.5,.35,.65,.23,.77])for(const d of [-1,1]){
        const u=s.lo+(s.hi-s.lo)*t,v=s.on, middle=s.axis===0?[u,v]:[v,u];
        const x=middle[0]+(s.axis===0?0:d*(w/2+8)),y=middle[1]+(s.axis===0?d*(h/2+8):0);
        const rect={x:x-w/2,y:y-h/2,w,h};
        if(rect.x<3||rect.y<3||rect.x+w>res.width-3||rect.y+h>res.height-3)continue;
        if(slots.some(r=>gBoxOverlap(r,rect))||lines.some(l=>gHits(l,rect,1.5)))continue;
        const end=s.axis===0?[x,v+d*7]:[v+d*7,y], leader=gSegment(middle,end);
        if(!gInFrame(end,{x:0,y:0,w:res.width,h:res.height},.5))continue;
        const leadBox={x:Math.min(middle[0],end[0]),y:Math.min(middle[1],end[1]),w:Math.abs(middle[0]-end[0]),h:Math.abs(middle[1]-end[1])};
        if(res.cards.some(r=>gHits(leader,r,10.25))||slots.some(r=>gHits(leader,r,1))||
           lines.some(l=>l!==s&&(gHits(l,leadBox,1)||gParallel(l,leader))))continue;
        lines.push(leader);slots.push(rect);labels.set(g,{rect,x,y,leader,text,count});break;
      }
      if(labels.has(g))break;
    }
  }
  return labels;
}

function makeScene(view,res,touching=[]) {
  const byId=new Map(res.cards.map(c=>[c.id,c]));
  const span=e=>{
    const a=byId.get(e.a),b=byId.get(e.b);
    return Math.abs(a.x-b.x)+Math.abs(a.y-b.y);
  };
  const config=boardSpecs[view.container];
  const priority=e=>e.b===config?.priorityTo&&config.priorityFrom?.includes(e.a)===true;
  // Let longest priority routes reserve shared corridors; leave other edges short.
  const ordered=[...view.defaultEdges].sort((a,b)=>Number(priority(b))-Number(priority(a))||
    (priority(a)&&priority(b)?span(b)-span(a):span(a)-span(b)));
  // Draw local relationships first rather than stretching long wires around the outside.
  // Keep the exact records available in the inspector and in the focused neighborhood.
  const shortened=config?.adjacentLayers?ordered.filter(e=>byId.get(e.b).rank-byId.get(e.a).rank<=1):ordered;
  const primary=config?shortened:shortened.slice(0,9);
  const active=new Set(touching.map(e=>e.id));
  const edges=[...new Map([...touching.slice().sort((a,b)=>span(a)-span(b)),...primary].map(e=>[e.id,e])).values()];
  const {routes,ports}=res.route(edges,{forward:!!res.layers,compact:!touching.length&&!config?.priorityTo});
  const wires=mergeWires(routes);
  const singleCaption=config&&res.columns>1;
  const captions=routeLabels(res,wires,g=>{
    const names=g.members[0].links[0];
    if(g.members.length>1){
      const groupName=singleCaption&&g.members.every(e=>e.links[0].labels[0]===names.labels[0])&&
        Object.hasOwn(config.groupCaption||{},names.labels[0])&&config.groupCaption[names.labels[0]];
      return {text:groupName?`${groupName} ×${g.members.length}`:String(g.members.length),count:true,priority:10+g.members.length};
    }
    const label=singleCaption?(names.caption||''):'';
    return {text:label,count:false,priority:config?.captionPriority?.includes(label)?3:1};
  });
  return {ports,wires,captions,count:routes.length,active};
}

function edgeTitle(e) {
  return `${nameOf(e.a)} → ${nameOf(e.b)}: ${[...new Set(e.links.flatMap(l=>l.labels))].join('; ')}`;
}
const drawSegment=({p,q})=>`M${p[0]},${p[1]}L${q[0]},${q[1]}`;
function drawWires(scene,res) {
  res.traceLayer.replaceChildren();res.portLayer.replaceChildren();
  const rendered=new Map();
  for(const wire of scene.wires){
    const {key,members,segments}=wire, lit=members.some(e=>scene.active.has(e.id));
    const linked=members.length>1, kind=members.every(e=>e.k===members[0].k)?members[0].k:'import';
    const title=linked?`${members.length} connections share this line`:edgeTitle(members[0]);
    const node=el('g',{class:`edge k-${kind}${lit?' hl':''}`,tabindex:0,role:'button','aria-label':title,'data-members':key},res.traceLayer);
    el('title',{},node).textContent=linked?members.map(edgeTitle).join(' · '):title;
    const d=segments.map(drawSegment).join(' ');
    el('path',{class:`trace${linked?' trunk':''}`,d,'data-wire':key},node);
    el('path',{class:'hit',d},node);
    const caption=scene.captions.get(wire);
    if(caption){
      const box=el('g',{'data-wire-label':key,'aria-hidden':true},node);
      el('path',{class:'wire-leader',d:drawSegment(caption.leader),'data-wire':key},node);
      if(caption.count){
        const {x,y,w,h}=caption.rect;el('rect',{class:'trunk-badge',x,y,width:w,height:h,rx:9},box);
      }
      el('text',{class:`wire-label${caption.count?' trunk-count':''}`,x:caption.x,y:caption.y},box).textContent=caption.text;
    }
    const choose=()=>select(linked?{edges:members}:{edge:members[0].id});
    node.onclick=ev=>{ev.stopPropagation();choose();};
    node.onkeydown=ev=>{if(ev.key==='Enter'||ev.key===' '){ev.preventDefault();choose();}};
    rendered.set(key,members);
  }
  for(const {p,card,side,related} of scene.ports){
    const out=related.some(e=>e.a===card), lit=related.some(e=>scene.active.has(e.id));
    const owners=[...rendered].filter(([,edges])=>edges.some(e=>related.includes(e))).map(([id])=>id);
    const group=el('g',{class:`edge k-${related[0].k}${lit?' hl':''}`,'aria-hidden':true},res.portLayer);
    el('circle',{class:out?'port':'port target',cx:p[0],cy:p[1],r:related.length>1?3.45:2.8,
      'data-port-card':card,'data-port-side':side,'data-port-owner':owners.join(' ')},group);
  }
  svg.dataset.linksShown=scene.count;
}
function draw(view,res) {
  vp.replaceChildren();
  res.traceLayer=el('g',{class:'edges'},vp);
  for(const mark of res.marks)el('text',{class:'layer-number','data-layer-label':mark.id,
    x:mark.x,y:mark.y+mark.h/2,'aria-hidden':true},vp).textContent=mark.text;
  const cards=el('g',{},vp);res.portLayer=el('g',{class:'edges'},vp);
  state.chipEls=new Map();
  for(const c of res.cards){
    const group=el('g',{class:'node','data-ref':c.id,transform:`translate(${c.x},${c.y})`},cards);
    const card=el('foreignObject',{width:c.w,height:c.h},group);
    card.append(div('fo-pad',makeCard(c.id)));
    card.querySelector('.card-hit').onclick=ev=>{ev.stopPropagation();select(c.id);};
    card.querySelector('.drill')?.addEventListener('click',ev=>{ev.stopPropagation();open(c.id);});
    group.ondblclick=ev=>{if(!ev.target.closest('.drill')&&drillable(c.id))open(c.id);};
    if(res.base.count<view.edges.length){
      const hover=ref=>{if(state.hover!==ref){state.hover=ref;refreshSelection();}};
      group.onpointerenter=ev=>{if(ev.pointerType!=='touch')hover(c.id);};
      group.onpointerleave=ev=>{if(ev.pointerType!=='touch'&&state.hover===c.id)hover(null);};
      group.onfocusin=ev=>{if(ev.target.matches(':focus-visible'))hover(c.id);};
      group.onfocusout=ev=>{if(!group.contains(ev.relatedTarget)&&state.hover===c.id)hover(null);};
    }
    state.chipEls.set(c.id,group);
  }
  svg.dataset.gutter=res.gutter;
}
function refreshSelection() {
  const {layout:res,view,selected,hover,flow}=state;
  const ref=hover||(typeof selected==='string'?selected:null);
  const from=flow?.flow.steps[flow.i].ref, to=flow?.flow.steps[flow.i+1]?.ref;
  const active=ref?view.edges.filter(e=>e.a===ref||e.b===ref):selected?.edges||view.edges.filter(e=>e.id===selected?.edge||e.a===from&&e.b===to);
  const neighbours=new Set(active.flatMap(e=>[e.a,e.b]));
  for(const [id,group] of state.chipEls){
    group.classList.toggle('sel',id===(ref||from));
    group.classList.toggle('hl',id===ref||id===from||id===to||neighbours.has(id));
    group.querySelector('.card-hit').setAttribute('aria-pressed',String(id===selected));
  }
  svg.classList.toggle('dim',Boolean(ref||from||active.length));
  const key=active.map(e=>e.id).join(' ');
  if(key!==res.sceneKey){
    if(res.traceLayer.contains(document.activeElement))stage.focus({preventScroll:true});
    res.sceneKey=key;
    drawWires(active.length?makeScene(view,res,active):res.base,res);
  }
}

function paintZoom() {
  const res = state.layout;
  if (!res) return;
  const width = Math.max(stage.clientWidth,Math.ceil(res.width*state.zoom)), height = Math.max(stage.clientHeight,Math.ceil(res.height*state.zoom));
  const x = Math.max(0,(width-res.width*state.zoom)/2), y = Math.max(0,(height-res.height*state.zoom)/2);
  svg.setAttribute('width',width); svg.setAttribute('height',height);
  vp.setAttribute('transform',`translate(${x},${y}) scale(${state.zoom})`);
  $('#scale').textContent = `${Math.round(state.zoom*100)}%`;
  $('#z-out').disabled = state.zoom<=.3;
  $('#z-in').disabled = state.zoom>=2.4;
}
function zoomAt(factor,cx=stage.clientWidth/2,cy=stage.clientHeight/2) {
  const before = vp.getCTM(), x=(stage.scrollLeft+cx-before.e)/state.zoom, y=(stage.scrollTop+cy-before.f)/state.zoom;
  state.zoom = clamp(state.zoom*factor,.3,2.4); paintZoom();
  const after = vp.getCTM();
  stage.scrollTo({left:x*state.zoom+after.e-cx,top:y*state.zoom+after.f-cy});
}
function fit(all = true) {
  if (!state.layout) return;
  state.zoom = all ? Math.min(state.base,stage.clientWidth/state.layout.width,stage.clientHeight/state.layout.height) : state.base;
  paintZoom(); stage.scrollTo(0,0);
}
let drag;
svg.addEventListener('pointerdown', ev => {
  if (ev.pointerType==='touch'||ev.button!==0||ev.target.closest('.node,.edge')) return;
  drag = {x:ev.clientX,y:ev.clientY,left:stage.scrollLeft,top:stage.scrollTop,id:ev.pointerId};
  svg.setPointerCapture(ev.pointerId);
},{signal});
svg.addEventListener('pointermove', ev => {
  if (drag?.id===ev.pointerId) stage.scrollTo(drag.left+drag.x-ev.clientX,drag.top+drag.y-ev.clientY);
},{signal});
svg.addEventListener('lostpointercapture', () => { drag=undefined; },{signal});
stage.addEventListener('wheel',ev => {
  if (!(ev.ctrlKey||ev.metaKey)) return;
  ev.preventDefault(); const r=stage.getBoundingClientRect(); zoomAt(Math.exp(-ev.deltaY*.008),ev.clientX-r.left,ev.clientY-r.top);
},{passive:false,signal});
$('#z-in').onclick=()=>zoomAt(1.25); $('#z-out').onclick=()=>zoomAt(.8); $('#z-fit').onclick=()=>fit();

function hash(container, sel) {
  const query=new URLSearchParams();
  if (container!=='root') query.set('v',container);
  if (typeof sel==='string') query.set('s',connEntity(sel));
  return '#'+(query.toString()||'overview');
}
function readHash() {
  const query=new URLSearchParams(location.hash.slice(1)), v=query.get('v'), s=query.get('s');
  return {container:parentOf.has(v)?v:'root',selected:parentOf.has(s)?s:null};
}
function navigate(container, selected=null, push=true, keepFlow=false) {
  const changed=container!==state.container;
  state.container=container; state.selected=selected; state.hover=null; state.guide=false;
  if (!keepFlow) state.flow=null;
  if (push && location.hash!==hash(container,selected)) history.pushState(null,'',hash(container,selected));
  if (changed || !state.layout) render();
  else { renderFlowBar(); refreshSelection(); renderPanel(); }
}
window.addEventListener('popstate',()=>{ const q=readHash(); navigate(q.container,q.selected,false); },{signal});
function reveal(ref) {
  const item=connEntity(ref);
  navigate(visibleKids(state.container).includes(item)?state.container:parentOf.get(item)||'root',item);
  const card=state.chipEls.get(item);
  if (card) {
    const r=card.getBoundingClientRect(), frame=stage.getBoundingClientRect();
    if (r.left<frame.left||r.right>frame.right||r.top<frame.top||r.bottom>frame.bottom)
      stage.scrollBy((r.left+r.right-frame.left-frame.right)/2,(r.top+r.bottom-frame.top-frame.bottom)/2);
  }
  if (mobile.matches) setPanel(true,true);
}
function open(ref) {
  if (ref.startsWith('x:')) { reveal(ref); return; }
  if (!drillable(ref)) { select(ref); return; }
  if (mobile.matches) setPanel(false);
  navigate(ref);
  $('#board-title').focus({preventScroll:true});
}
function select(selected) {
  state.flow=null; state.guide=false; state.selected=selected;
  if (location.hash!==hash(state.container,selected))
    history.pushState(null,'',hash(state.container,selected));
  renderFlowBar(); refreshSelection(); renderPanel(); setPanel(true,mobile.matches);
}
function setPanel(on,jump=false) {
  const toggle=$('#btn-panel'); panel.hidden=!on; $('.map-layout').classList.toggle('no-panel',!on);
  toggle.setAttribute('aria-expanded',String(on));
  if (on&&jump) { panel.scrollIntoView({block:'nearest'}); panel.focus({preventScroll:true}); }
}
$('#btn-panel').onclick=()=>setPanel(panel.hidden,panel.hidden&&mobile.matches);

function renderContext() {
  const container=state.container;
  const path=chain(container).slice().reverse();
  const section=G.map.views.find(([id])=>id!=='root'&&path.includes(id))?.[0] ??
    (path.slice(1).some(id=>boardSpecs[id])?null:'root');
  const crumbName=id=>viewLabels.get(id)||boardSpecs[id]?.title||nameOf(id);
  const crumbs=$('#crumbs');
  crumbs.hidden=path.length<=2;
  crumbs.replaceChildren(...(crumbs.hidden?[]:[
    ...path.slice(0,-1).flatMap(id=>[crumb(id,crumbName(id)),dom('span',{'aria-hidden':'true'},'/')]),
    dom('span',{},crumbName(container)),
  ]));
  const {edges,feedback,layers}=state.view, shown=state.layout.base.count;
  const used=new Set(edges.map(e=>e.k)), types=[...new Set([...kinds,...used])].filter(k=>used.has(k));
  const swatches=types.map(k=>span(`k-${k}`,dom('i',{'aria-hidden':'true'}),titleFor(k)));
  if(!swatches.length)swatches.push(dom('span',{},'No connections between these cards; select a card to see its source.'));
  if(edges.length>shown)swatches.push(span('legend-note',
    `${shown} of ${edges.length} direct links · ${feedback?.length?'Mutual links are shown on selection':'Select a card to trace its connections'}${layers?' · Read top to bottom':''}`));
  $('#legend-keys').replaceChildren(...swatches);
  for(const a of $('#tabs').children){
    if(a.dataset.crumb===section)a.setAttribute('aria-current','page');
    else a.removeAttribute('aria-current');
  }
}
function render() {
  const view=buildView(state.container), available=$('.map-frame').clientWidth;
  const res=cardGrid(view,available);
  res.base=makeScene(view,res);
  state.view=view;state.layout=res;state.hover=null;
  draw(view,res);renderContext();renderFlowBar();renderPanel();
  state.base=Math.min(1,available/res.width);
  const height=Math.max(240,Math.ceil(res.height*state.base));
  $('.map-layout').style.setProperty('--stage-height',`${height}px`);
  fit(false);refreshSelection();
}

const crumb=(ref,label)=>dom('a',{href:hash(ref),'data-crumb':ref},label);
const row=(label,desc,ref,extra='',action='item')=>button('row',{[`data-${action}`]:ref},
  span('dot'),span('rt',span('rn',label),desc&&span('rd',desc)),extra&&span('rc',extra));
const itemRow=(ref,more=false)=>{const i=info(ref); return row(i.name,more?i.desc:'',ref);};
const sec=(title,body,kind='')=>children([body]).length?div(`sec ${kind}`,dom('h3',{},title),body):null;
const header=(tag,title,desc)=>[div('ph',tag),dom('h2',{class:'pt'},title),desc&&para(desc)];
const tile=(n,unit)=>dom('div',{},dom('b',{},n.toLocaleString('en-US')),dom('span',{},unit));
const disclosure=(title,rows)=>rows.length?dom('details',{class:'sec link-list'},
  dom('summary',{},`${title} · ${rows.length}`),rows):null;
const description=(title,...content)=>dom('div',{},dom('dt',{},title),dom('dd',{},...content));
const evidence=(rows)=>dom('dl',{class:'evidence'},rows);
function summaryPanel() {
  const i=info(state.container), config=boardSpecs[state.container];
  const grouped=state.layout.layers?.map((refs,i)=>[`Layer ${i+1}`,refs])||config?.groups||[['On this board',state.view.visible]];
  const groups=grouped.map(([name,refs])=>[div('group-h',name),refs.map(ref=>itemRow(ref))]);
  const links=state.view.edges.map(e=>row(nameOf(e.a)+' → '+nameOf(e.b),e.links[0]?.labels[0],e.id,'','edge'));
  return [
    div('sec',header(config?.brief||'Current view',config?.inspector||i.name,i.desc),
      config?.stats?.length&&div('stats',config.stats.map(([n,unit])=>tile(n,unit)))),
    sec(state.container==='root'?'Systems':'Parts',groups,'groups'),
    disclosure('What crosses each line',links),
  ];
}
function guidePanel() {
  const action=G.map.tourAction, flow=G.flows.find(f=>f.id===action?.flow);
  return [
    div('sec',header('Reading order','Start here','Short stops before the first full walkthrough.')),
    sec('Read in order',G.tour.map((s,i)=>row(`${i+1}. ${s.title}`,s.note,s.ref))),
    flow&&sec(action.title,row(flow.title,flow.description,flow.id,'','start-flow')),
  ];
}
function itemPanel(ref) {
  const real=connEntity(ref), i=info(real), n=i.n;
  const kids=visibleKids(real);
  const bits=Object.entries(n.facts||{}).filter(([,v])=>v!==null && v!=='' && (!Array.isArray(v)||v.length));
  const facts=bits.map(([k,v])=>description(k.replace(/([A-Z])/g,' $1'),Array.isArray(v)?v.join(', '):String(v)));
  const touching=G.links.filter(l => !l.structural && (l.a===real||l.b===real) && (!l.board||l.board===state.container));
  const connects=touching.map(l=>row(`${nameOf(l.a)} → ${nameOf(l.b)}`,`${l.labels.join('; ')}${l.desc?' · '+l.desc:''}`,l.a===real?l.b:l.a));
  const openable=drillable(real)&&state.container!==real;
  return [
    div('sec',header(n.evidenceKind||'Part',i.name,i.desc),n.details&&para(n.details),
      openable&&div('panel-actions',button('button primary',{'data-open':real},'Open inside ',iconI('drill')))),
    sec('Source & documentation',evidence([
      description('Source anchor',dom('code',{},`${n.source.path}:${n.source.line}`)),
      n.doc&&description('Documentation',dom('strong',{},n.doc.heading),dom('code',{},`${n.doc.path}#${n.doc.slug}`)),
    ])),
    facts.length?sec('Declarations',evidence(facts)):null,
    sec('Inside',kids.map(id=>itemRow(id,true))),
    disclosure('Connections',connects),
  ];
}
function edgePanel(e) {
  return [
    div('sec',header(titleFor(e.k),nameOf(e.a)+' → '+nameOf(e.b),'')),
    sec('What travels on this line',e.links.map(l=>para(`${l.labels.join('; ')}${l.desc?' · '+l.desc:''}`))),
    sec('Connected parts',[itemRow(connEntity(e.a),true),itemRow(connEntity(e.b),true)]),
  ];
}
function renderPanel() {
  const sel=state.selected, edge=sel?.edge&&state.view.edges.find(e=>e.id===sel.edge);
  const body=state.guide?guidePanel():sel?.edges?sel.edges.map(edgePanel):edge?edgePanel(edge):
    typeof sel==='string'?itemPanel(sel):boardSpecs[state.container]?summaryPanel():itemPanel(state.container);
  const flags=G.map.violations.length&&boardSpecs[state.container]?.showViolations&&!sel&&!state.guide?
    sec('Source rule flags',G.map.violations.map(v=>para(`${v.message} · ${v.source.path}:${v.source.line}`))):null;
  panel.replaceChildren(...children([
    div('panel-top',button('button secondary',{'data-close-panel':''},'Close details')),body,flags,
  ]));
  panel.scrollTop=0;
}
panel.onclick=ev=>{
  const b=ev.target.closest('button'); if (!b) return;
  if (b.hasAttribute('data-close-panel')) {setPanel(false);$('#btn-panel').focus();return;}
  if (b.dataset.item) reveal(b.dataset.item);
  if (b.dataset.open) open(b.dataset.open);
  if (b.dataset.edge) select({edge:b.dataset.edge});
  if (b.dataset.startFlow) startFlow(b.dataset.startFlow);
};

const menu=$('#flowmenu'), flowButton=$('#flows-btn');
menu.replaceChildren(...G.flows.map(f=>row(f.title,f.description,f.id,plural(f.steps.length,'step'),'start-flow')));
function toggleMenu(on) {menu.hidden=!on;flowButton.setAttribute('aria-expanded',String(on));}
flowButton.onclick=()=>{ toggleMenu(menu.hidden); if(!menu.hidden) menu.querySelector('button')?.focus(); };
menu.onclick=ev=>{const b=ev.target.closest('[data-start-flow]');if(b)startFlow(b.dataset.startFlow);};
document.addEventListener('click',ev=>{
  const a=ev.target.closest('a[data-crumb]');
  if(a&&!ev.metaKey&&!ev.ctrlKey&&!ev.shiftKey&&!ev.altKey){ev.preventDefault();navigate(a.dataset.crumb);}
  if(!ev.target.closest('#flowmenu,#flows-btn'))toggleMenu(false);
},{signal});
$('#start-here').onclick=()=>{state.guide=true;renderPanel();setPanel(true,mobile.matches);if(!mobile.matches)panel.focus({preventScroll:true});};
function startFlow(id) {
  const flow=G.flows.find(f=>f.id===id); if(!flow)return;
  toggleMenu(false); if(mobile.matches)setPanel(false);
  state.flow={flow,i:0}; flowStep(0);
}
function flowStep(i) {
  if(!state.flow)return;
  const {flow}=state.flow;
  if(i>=flow.steps.length){state.flow=null;renderFlowBar();refreshSelection();return;}
  state.flow.i=clamp(i,0,flow.steps.length-1);
  const a=flow.steps[state.flow.i].ref,b=flow.steps[state.flow.i+1]?.ref;
  navigate(b?lcaContainer(a,b):parentOf.get(a),null,true,true);
}
function renderFlowBar() {
  const container=state.container;
  const title=container==='root'?viewLabels.get(container):boardSpecs[container]?.title;
  $('#board-title').textContent=state.flow?.flow.title||title||nameOf(container);
  const bar=$('#flowbar');bar.hidden=!state.flow;
  if(!state.flow){bar.replaceChildren();return;}
  const {flow,i}=state.flow;
  bar.replaceChildren(
    dom('div',{},div('fk',`Step ${i+1} / ${flow.steps.length}`),
      dom('strong',{},nameOf(flow.steps[i].ref)),dom('p',{},flow.steps[i].note)),
    div('controls',button('button secondary icon',{'data-direction':'back','aria-label':'Previous step',
      ...(i===0?{disabled:''}:{})},iconI('left')),
      button('button primary',{'data-direction':'next'},i+1===flow.steps.length?'Done':'Next step'),
      button('button secondary icon',{'data-direction':'close','aria-label':'Close walkthrough'},iconI('x'))));
  for(const b of bar.querySelectorAll('button')) b.onclick=()=>{
    const next=b.dataset.direction==='next'?i+1:b.dataset.direction==='back'?i-1:flow.steps.length;
    flowStep(next); bar.querySelector(`[data-direction="${b.dataset.direction}"]:enabled`)?.focus({preventScroll:true});
  };
}

const search=$('#search'), dialog=$('#palette'), results=$('#results');
const index=G.nodes.map(n=>({id:'n:'+n.id,name:n.label,desc:n.summary,path:`${n.inventoryId||n.id} ${n.source.path}`,kind:n.evidenceKind||n.kind}));
const searchCaption=text=>dom('p',{class:'search-caption'},text);
function runSearch() {
  const terms=search.value.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if(!terms.length){results.replaceChildren(searchCaption('Try a part name, service, permission or repository path.'));return;}
  let scored=[];
  for (const it of index) {
    const n = it.name.toLowerCase(), d = it.desc.toLowerCase(), p = it.path.toLowerCase();
    let s = 0;
    for (const t of terms) {
      const sc = n === t ? 30 : n.startsWith(t) ? 20 : n.includes(t) ? 12 : p.includes(t) ? 6 : d.includes(t) ? 4 : 0;
      if (!sc) { s = 0; break; }
      s += sc;
    }
    if (s) scored.push([s - n.length * 0.02, it]);
  }

  const rows=scored.sort((a,b)=>b[0]-a[0]).slice(0,24).map(([,it])=>row(it.name,it.desc,it.id,it.kind));
  results.replaceChildren(...(rows.length?rows:[searchCaption('No matching parts. Try a shorter name or a different path.')]));
}
function openPalette() {if(dialog.open)return;dialog.showModal();runSearch();search.focus();}
$('#search-btn').onclick=openPalette;
$('#search-btn').onkeydown=ev=>{if(ev.key==='Enter'||ev.key===' '){ev.preventDefault();openPalette();}};
$('#close-search').onclick=()=>dialog.close();search.oninput=runSearch;
function pickResult(b){if(b){dialog.close();reveal(b.dataset.item);}}
results.onclick=ev=>pickResult(ev.target.closest('button'));
search.onkeydown=ev=>{
  if(ev.key==='Enter'){ev.preventDefault();pickResult(results.querySelector('button'));}
  if(ev.key==='ArrowDown'){ev.preventDefault();results.querySelector('button')?.focus();}
};
results.onkeydown=ev=>{
  if(ev.key==='ArrowUp'){ev.preventDefault();(ev.target.previousElementSibling||search).focus();}
  if(ev.key==='ArrowDown'){ev.preventDefault();ev.target.nextElementSibling?.focus();}
};
window.addEventListener('keydown',ev=>{
  if(dialog.open||(ev.target.matches('input,textarea')&&ev.target.id!=='search-btn'))return;
  if(ev.key==='/'||(ev.key==='k'&&(ev.metaKey||ev.ctrlKey))){ev.preventDefault();openPalette();}
  else if(ev.key==='Escape'&&!menu.hidden){toggleMenu(false);flowButton.focus();}
  else if(ev.key==='Escape'&&state.flow)flowStep(state.flow.flow.steps.length);
  else if(ev.key==='Escape'&&!panel.hidden&&mobile.matches){setPanel(false);$('#btn-panel').focus();}
  else if(ev.key==='Escape'&&(state.selected||state.hover)){state.hover=null;select(null);}
  else if(ev.key==='ArrowRight'&&state.flow)flowStep(state.flow.i+1);
  else if(ev.key==='ArrowLeft'&&state.flow)flowStep(state.flow.i-1);
  else if(ev.key==='f'&&!ev.ctrlKey&&!ev.metaKey)fit();
},{signal});
$('#tabs').replaceChildren(...G.map.views.map(([ref,label])=>crumb(ref,label)));
if(dialog.open)runSearch();
const initial=readHash(); state.container=initial.container; state.selected=initial.selected;
state.guide=saved?.guide??false;
const flow=G.flows.find(row=>row.id===saved?.flow);
if(flow)state.flow={flow,i:Math.min(saved.step,flow.steps.length-1)};
setPanel(saved?.panel??(!mobile.matches||!!initial.selected));
const frame=$('.map-frame');
let lastWidth;
function refresh(){
  if(frame.clientWidth && frame.clientWidth!==lastWidth) {lastWidth=frame.clientWidth;render();}
}
const observer=new ResizeObserver(refresh);
signal.addEventListener('abort',()=>observer.disconnect(),{once:true});
const ready=document.fonts.ready.then(()=>{if(!signal.aborted){refresh();observer.observe(frame);}});
return {ready,save:()=>({guide:state.guide,panel:!panel.hidden,flow:state.flow?.flow.id,step:state.flow?.i})};
}
