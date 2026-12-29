"use strict";
// Living pictures: a photograph behind ribbed glass that never stands still.
// Which one, how it is cut and how the glass is made follow from the name, so
// every worker keeps a picture of its own. One drawing surface serves all of
// them, and only what is on the screen is drawn. Without WebGL, or when motion
// is unwanted, the picture stays and does not move.
// The same file is used by the app and by the website of the market.
const living = (() => {
  // Where the figure is, from the left and from the top
  const PICTURES = [["hand", .5, .4], ["walk", .42, .45], ["work", .52, .5], ["two", .47, .4], ["person", .7, .35], ["wave", .5, .3]];
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches, all = new Map(), shown = new Set(), pictures = new Map();
  let gl, places, waiting = 0, last = 0;

  const TEXT = `
precision highp float;
uniform sampler2D pic; uniform vec2 size, mouse, focus; uniform float time, force, ratio, seed, turn, near, ribs, aspect;
float hash(vec2 p){ p=fract(p*vec2(123.34,456.21)); p+=dot(p,p+45.32); return fract(p.x*p.y); }
float noise(vec2 p){ vec2 i=floor(p),f=fract(p); f=f*f*(3.-2.*f); return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y)*2.-1.; }
float look(vec2 uv){ if(turn<0.) uv.x=1.-uv.x; return texture2D(pic,clamp(uv,.003,.997)).r; }
void main(){
  vec2 px=vec2(gl_FragCoord.x,size.y-gl_FragCoord.y)/ratio, whole=size/ratio, at=px/whole;
  float close=exp(-dot(px-mouse,px-mouse)/16000.)*force;
  float warp=noise(px*vec2(.028,.006)+seed)*.5+noise(px*vec2(.008,.009)+seed*1.7+time*.09)*(.5+.8*at.x)
    +sin(px.y/23.+px.x/140.+seed+time*.5)*(.12+close*.6);
  float rib=px.x/ribs+warp, u=fract(rib)*2.-1.;
  vec2 to=px+vec2((u*.75+u*u*u*.7)*ribs*(1.+close*2.4),noise(px*.05+seed)*3.);
  to+=vec2(sin(time*.31+seed)*whole.x*.022,cos(time*.23+seed*2.)*whole.y*.014);
  // Like "cover", closer, and with the figure in the middle
  float wide=max(whole.x,whole.y*aspect)*(near+.13+.03*sin(time*.19+seed)); vec2 full=vec2(wide,wide/aspect);
  vec2 room=max(full-whole,0.), edge=min(room*.5,vec2(ribs*1.6+whole.x*.022,4.+whole.y*.014)); // never past the photograph
  vec2 f=vec2(turn<0.?1.-focus.x:focus.x,focus.y), start=clamp(f*full-whole*.5,edge,room-edge);
  vec2 uv=(start+to)/full;
  // The photographs have fine ribs of their own; they are smoothed away first
  float c=0.; for(int i=-3;i<4;i++) c+=look(uv+vec2(float(i)*.0032,0.)); c/=7.;
  c+=.10*sin(time*.4+seed+at.x*3.+at.y*2.)*c;                                   // the light behind it wanders
  c*=1.+.17*cos(rib*6.28318)+close*.45;
  c=pow(clamp((c-.02)*1.12,0.,1.),1.02)*.95;
  c+=(hash(px+fract(time)*61.)-.5)*.045*(.35+c);
  gl_FragColor=vec4(vec3(c),1);
}`;

  // A number between 0 and 1 for each use, always the same for the same name
  const lots = (name) => {
    let h = 2166136261;
    for (const c of name) h = Math.imul(h ^ c.codePointAt(0), 16777619);
    return () => { h = Math.imul(h ^ (h >>> 15), 2246822507) + 0x9e3779b9 | 0; return ((h ^ (h >>> 13)) >>> 0) / 4294967296; };
  };

  function begin() {
    if (gl !== undefined) return gl;
    const surface = document.createElement("canvas");
    gl = surface.getContext("webgl", { antialias: false, powerPreference: "low-power" });
    if (!gl) return gl;
    const program = gl.createProgram();
    for (const [kind, text] of [[gl.VERTEX_SHADER, "attribute vec2 p;void main(){gl_Position=vec4(p,0,1);}"], [gl.FRAGMENT_SHADER, TEXT]]) {
      const s = gl.createShader(kind);
      gl.shaderSource(s, text); gl.compileShader(s); gl.attachShader(program, s);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return (gl = null);
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const p = gl.getAttribLocation(program, "p");
    gl.enableVertexAttribArray(p); gl.vertexAttribPointer(p, 2, gl.FLOAT, false, 0, 0);
    places = Object.fromEntries(["size", "mouse", "focus", "time", "force", "ratio", "seed", "turn", "near", "ribs", "aspect"].map((n) => [n, gl.getUniformLocation(program, n)]));
    // The photograph below each one is seen again
    surface.addEventListener("webglcontextlost", () => { gl = null; for (const c of all.keys()) c.width = c.width; });
    return gl;
  }
  function picture(name) {
    if (pictures.has(name)) return pictures.get(name);
    const one = { ready: false, aspect: 1 }, image = new Image();
    pictures.set(name, one);
    image.onload = () => {
      if (!gl) return;
      one.texture = gl.createTexture(); one.aspect = image.naturalWidth / image.naturalHeight;
      gl.bindTexture(gl.TEXTURE_2D, one.texture);
      for (const [k, v] of [[gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE], [gl.TEXTURE_MIN_FILTER, gl.LINEAR]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB, gl.RGB, gl.UNSIGNED_BYTE, image);
      one.ready = true; next();
    };
    image.src = `/${name}.webp`;
    return one;
  }

  const next = () => { waiting ||= requestAnimationFrame(draw); };
  function draw(now) {
    waiting = 0;
    if (!gl || !shown.size) return;
    if (!still) next();
    if (!still && now - last < 30) return; // about 30 times a second is enough
    last = now;
    for (const c of shown) {
      const s = all.get(c), from = picture(s.name);
      if (!from.ready || !s.w) continue;
      const surface = gl.canvas, w = Math.round(s.w * s.ratio), h = Math.round(s.h * s.ratio);
      if (surface.width < w || surface.height < h) { surface.width = Math.max(surface.width, w); surface.height = Math.max(surface.height, h); }
      if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
      s.x += (s.tx - s.x) * .12; s.y += (s.ty - s.y) * .12; s.force += (s.wanted - s.force) * .08;
      gl.viewport(0, 0, w, h); gl.bindTexture(gl.TEXTURE_2D, from.texture);
      gl.uniform2f(places.size, w, h); gl.uniform2f(places.mouse, s.x, s.y); gl.uniform2f(places.focus, s.fx, s.fy);
      for (const [k, v] of [["time", still ? 0 : now / 1000 % 3600], ["force", s.force], ["ratio", s.ratio], ["seed", s.seed], ["turn", s.turn], ["near", s.near], ["ribs", s.ribs], ["aspect", from.aspect]]) gl.uniform1f(places[k], v);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      c.getContext("2d").drawImage(surface, 0, surface.height - h, w, h, 0, 0, w, h);
    }
  }

  const sizes = new ResizeObserver((list) => {
    for (const { target, contentRect: r } of list) { const s = all.get(target); if (s) Object.assign(s, { w: r.width, h: r.height, ratio: Math.min(devicePixelRatio || 1, 1.5) }); }
    next();
  });
  const seen = new IntersectionObserver((list) => {
    for (const { target, isIntersecting } of list) {
      if (isIntersecting) shown.add(target);
      else { shown.delete(target); if (!target.isConnected) { all.delete(target); sizes.unobserve(target); seen.unobserve(target); } }
    }
    next();
  }, { rootMargin: "80px" });

  /// The picture that belongs to `name`. `which` asks for a certain photograph.
  return (name, which) => {
    const lot = lots(name), c = document.createElement("canvas"), pick = lot();
    const [file, fx, fy] = PICTURES.find((p) => p[0] === which) || PICTURES[Math.floor(pick * PICTURES.length)];
    const s = { name: file, fx, fy, turn: !which && lot() < .5 ? -1 : 1, near: which ? 1 : 1 + lot() * .22, ribs: which ? 13 : 7 + lot() * 9, seed: lot() * 40, w: 0, h: 0, ratio: 1, x: 0, y: 0, tx: 0, ty: 0, force: 0, wanted: 0 };
    c.className = "living";
    c.setAttribute("aria-hidden", "true");
    c.style.backgroundImage = `url(/${file}.webp)`;
    c.style.backgroundPosition = `${fx * 100}% ${fy * 100}%`;
    if (!begin()) return c;
    all.set(c, s);
    sizes.observe(c); seen.observe(c);
    // The glass bends where the pointer is, also when it is over the words
    if (!still) queueMicrotask(() => {
      const over = c.parentElement || c;
      over.addEventListener("pointermove", (e) => { const r = c.getBoundingClientRect(); s.tx = e.clientX - r.left; s.ty = e.clientY - r.top; if (!s.wanted && s.force < .05) { s.x = s.tx; s.y = s.ty; } s.wanted = 1; });
      over.addEventListener("pointerleave", () => { s.wanted = 0; });
    });
    return c;
  };
})();
