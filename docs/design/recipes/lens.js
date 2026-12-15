// Koaxia TTS, Stage design: Liquid Glass button lens (reference code from the final mock-up).
//
// Each button refracts the scene behind it through a capsule lens. For every distinct button size the script
// draws an edge map on a canvas (red/green = the outward normal, strongest in the outer 46% of the height),
// wraps it in an SVG filter (feImage -> feDisplacementMap, user-space pixels, sRGB) with two passes (scale -44
// for red, -52 for green-blue, screen-blended) for a hint of dispersion, and sets the button's --lens to
// url(#id). stage.css uses it as: backdrop-filter: var(--lens,) blur(2.2px) saturate(1.8) brightness(...).
//
// For the app (app/ui, no bundler):
// - Make it a module (app/ui/js/lens.js) imported by main.js; build maps on resize only, never per frame.
// - CSP: feImage loads a data: URL, so img-src needs data: (check app/shell's CSP before shipping).
// - html.fg-lite (software rendering, no GPU compositing, "Glass: Solid") skips the lens; stage.css clears --lens.
// - The pointer-follow highlight only sets two custom properties; it never animates while the pointer is still.
// - Buttons must not sit inside another backdrop-filter element (a backdrop inside a backdrop sees nothing).
{const sel='.btn.p,button.speak,button.big,.upill[data-u=restart],.btn.q',NS='http://www.w3.org/2000/svg';
const defs=document.createElementNS(NS,'svg');defs.setAttribute('width',0);defs.setAttribute('height',0);defs.setAttribute('aria-hidden','true');defs.style.position='absolute';document.body.appendChild(defs);
const cache=new Map();let n=0;
function capsuleMap(w,h,bez){const c=document.createElement('canvas');c.width=w;c.height=h;const x=c.getContext('2d'),im=x.createImageData(w,h),r=h/2;
 for(let j=0;j<h;j++)for(let i=0;i<w;i++){const px=i+.5,py=j+.5,cx=Math.min(Math.max(px,r),w-r),dx=px-cx,dy=py-r,d=Math.hypot(dx,dy),edge=r-d,
  nx=d?dx/d:0,ny=d?dy/d:0,t=edge<0?0:Math.max(0,1-edge/bez),f=Math.pow(t,1.6),k=(j*w+i)*4;
  im.data[k]=128+nx*f*127;im.data[k+1]=128+ny*f*127;im.data[k+2]=128;im.data[k+3]=255}
 x.putImageData(im,0,0);return c.toDataURL()}
function lensFor(w,h){const key=w+'x'+h;if(cache.has(key))return cache.get(key);const id='blens'+(n++),f=document.createElementNS(NS,'filter');
 for(const [k,v] of [['id',id],['x',0],['y',0],['width',w],['height',h],['filterUnits','userSpaceOnUse'],['primitiveUnits','userSpaceOnUse'],['color-interpolation-filters','sRGB']])f.setAttribute(k,v);
 f.innerHTML=`<feImage href="${capsuleMap(w,h,h*.46)}" x="0" y="0" width="${w}" height="${h}" result="m"/><feDisplacementMap in="SourceGraphic" in2="m" scale="-44" xChannelSelector="R" yChannelSelector="G" result="d1"/><feColorMatrix in="d1" values="1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0" result="r"/><feDisplacementMap in="SourceGraphic" in2="m" scale="-52" xChannelSelector="R" yChannelSelector="G" result="d2"/><feColorMatrix in="d2" values="0 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 1 0" result="gb"/><feBlend in="r" in2="gb" mode="screen"/>`;
 defs.appendChild(f);const v=`url(#${id})`;cache.set(key,v);return v}
const ro=new ResizeObserver(es=>{for(const e of es){const b=e.target,w=Math.round(b.offsetWidth),h=Math.round(b.offsetHeight);if(w>0&&h>0)b.style.setProperty('--lens',lensFor(w,h))}});
const watch=()=>document.querySelectorAll(sel).forEach(b=>{if(!b.dataset.lensed){b.dataset.lensed=1;ro.observe(b)}});watch();
new MutationObserver(watch).observe(document.body,{childList:true,subtree:true});
document.addEventListener('pointermove',e=>{const b=e.target.closest&&e.target.closest(sel);if(!b)return;const r=b.getBoundingClientRect();
 b.style.setProperty('--mx',((e.clientX-r.left)/r.width*100).toFixed(1)+'%');b.style.setProperty('--my',((e.clientY-r.top)/r.height*100-40).toFixed(1)+'%')},{passive:true});
document.addEventListener('pointerout',e=>{const b=e.target.closest&&e.target.closest(sel);if(b&&!b.contains(e.relatedTarget)){b.style.removeProperty('--mx');b.style.removeProperty('--my')}},{passive:true});}
