import { roles, rgb, INK, PAPER } from './palette.js';
import { restPose } from './rig.js';

const MORPH = 0.24;

const CHAR = {
  blob: 0,
  bear: 2,
  dog: 4,
  robot: 6,
  floppy: 11,
  pet: 12,
  phone: 13,
  invader: 14,
  star: 15,
  duck: 17,
  mushroom: 19,
  cloud: 77,
  bolt: 22,
  'crystal-kite': 24,
  drop: 26,
  cube: 28,
  sphere: 29,
  tv: 32,
  helmet: 33,
  computer: 35,
  monitor: 38,
  rover: 40,
  handheld: 41,
  top: 44,
  unicycle: 45,
  owl: 47,
  clover: 48,
  hexagon: 49,
  triangle: 50,
  diamond: 62,
  pill: 74,
  'penguin-2': 53,
  'floppy-bot': 54,
  elephant: 55,
  octopus: 56,
  hedgehog: 58,
  'crystal-scoop-wide': 59,
  ghost: 60,
  'ufo-2': 63,
  'pixel-heart': 64,
  'pixel-skull': 65,
  'pixel-cat': 66,
  'pixel-slime': 67,
  'pixel-rocket': 68,
  'pixel-cactus': 69,
  'pixel-potion': 70,
  'pixel-star': 71,
};
const HEAD = { none: 0, cap: 1, beanie: 2, headphones: 6, headband: 9, pencil: 10 };
const FACE = { none: 0, shades: 2, goggles: 10, cateye: 14 };
const BODY = { none: 0, bowtie: 1 };

const VERT = `#version 300 es
void main(){
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`;

const FRAG = `#version 300 es
precision highp float;
out vec4 outColor;

uniform vec2 uRes;
uniform vec3 uView;
uniform int uCA, uCB;
uniform float uMorph;
uniform int uHead, uFace, uBody;
uniform vec3 uBase, uShade, uLine, uLight, uOnLine;
uniform mat3 uRot;
uniform vec2 uOffset;
uniform vec2 uScale;
uniform vec4 uEye;
uniform float uMood, uEyeScale;
uniform vec2 uSway;
uniform float uGround;
uniform float uGhost;
uniform int uLoop;
uniform int uProbe;
uniform float uFit[6];

struct Kit {
  vec3 eye; float tilt;
  vec2 hat;
  vec3 shape;
  vec4 dome;
  vec2 slab;
  vec3 box;
  vec2 ear;
  float headX;
  vec2 flags;
  float taper;
};
float gPx; vec3 gEye; float gEyeTilt; vec2 gHat; vec3 gEyeShape; vec4 gDome; vec2 gSlab; vec3 gBox; vec2 gEar; float gHeadX;
float gVisor; float gSquare; int gGem; float gTaper; vec2 gTie; vec2 gPhones; vec2 gTop;

mat2 rot(float a){ float c = cos(a), s = sin(a); return mat2(c, -s, s, c); }
float smin(float a, float b, float k){ float h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0); return mix(b, a, h) - k * h * (1.0 - h); }
float smax(float a, float b, float k){ return -smin(-a, -b, k); }
vec2 U(vec2 a, vec2 b){ return a.x < b.x ? a : b; }
float aa(float d){ return smoothstep(gPx, -gPx, d); }

float sdCapY(vec3 p, float a, float b, float r){ p.y -= clamp(p.y, a, b); return length(p) - r; }
float sdCap(vec3 p, vec3 a, vec3 b, float r){ vec3 pa = p - a, ba = b - a; float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0); return length(pa - ba * h) - r; }
float sdCone(vec3 p, vec3 a, vec3 b, float ra, float rb){ vec3 pa = p - a, ba = b - a; float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0); return length(pa - ba * h) - mix(ra, rb, h); }
float sdRoundCone(vec3 p, float r1, float r2, float h){
  float b = (r1 - r2) / h;
  float a = sqrt(1.0 - b * b);
  vec2 q = vec2(length(p.xz), p.y);
  float k = dot(q, vec2(-b, a));
  if(k < 0.0) return length(q) - r1;
  if(k > a * h) return length(q - vec2(0.0, h)) - r2;
  return dot(q, vec2(a, b)) - r1;
}
float sdEll(vec3 p, vec3 r){ float k0 = length(p / r); float k1 = length(p / (r * r)); return k0 * (k0 - 1.0) / max(k1, 1e-4); }
float sdBox(vec3 p, vec3 b, float r){ vec3 q = abs(p) - b; return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0) - r; }
float sdCyl(vec3 p, float r, float h, float rd){ vec2 d = abs(vec2(length(p.xz), p.y)) - vec2(r, h) + rd; return min(max(d.x, d.y), 0.0) + length(max(d, 0.0)) - rd; }
float sdTorZ(vec3 p, float R, float r){ return length(vec2(length(p.xy) - R, p.z)) - r; }

float sdRect(vec2 p, vec2 b){ vec2 d = abs(p) - b; return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0); }
float sdHex(vec2 p, float r){ const vec3 k = vec3(-0.8660254, 0.5, 0.5773503); p = abs(p); p -= 2.0 * min(dot(k.xy, p), 0.0) * k.xy; p -= vec2(clamp(p.x, -k.z * r, k.z * r), r); return length(p) * sign(p.y); }
float sdRhombus(vec2 p, vec2 b){ p = abs(p); float h = clamp(((b.x - 2.0 * p.x) * b.x - (b.y - 2.0 * p.y) * b.y) / dot(b, b), -1.0, 1.0); float d = length(p - 0.5 * b * vec2(1.0 - h, 1.0 + h)); return d * sign(p.x * b.y + p.y * b.x - b.x * b.y); }
float puff(float r, float z){ vec2 w = vec2(r, abs(z) - 0.10 - 0.06 * clamp(-r / 0.35, 0.0, 1.0)); return min(max(w.x, w.y), 0.0) + length(max(w, 0.0)) - 0.09; }
float sdTri(vec2 p, float r){ const float k = 1.7320508; p.x = abs(p.x) - r; p.y = p.y + r / k; if(p.x + k * p.y > 0.0) p = vec2(p.x - k * p.y, -k * p.x - p.y) / 2.0; p.x -= clamp(p.x, -2.0 * r, 0.0); return -length(p) * sign(p.y); }

const int[90] PIX = int[90](
  514, 886, 2047, 2047, 2047, 1022, 508, 136, 260, 0,
  32, 112, 248, 508, 1022, 2047, 2047, 2047, 990, 396,
  340, 508, 508, 1022, 1022, 1022, 1022, 1022, 508, 0,
  508, 508, 1022, 1022, 1022, 1022, 1022, 774, 514, 0,
  1022, 2047, 2047, 2047, 2047, 1022, 508, 248, 0, 0,
  626, 886, 1022, 508, 248, 248, 248, 248, 112, 32,
  248, 248, 248, 2040, 1279, 1273, 1273, 249, 248, 248,
  508, 1022, 1022, 1022, 1022, 508, 248, 112, 112, 248,
  514, 910, 990, 508, 508, 1022, 2047, 112, 112, 32);
const int[90] PIX_2 = int[90](
  0, 0, 886, 1022, 1022, 508, 136, 0, 0, 0,
  0, 32, 112, 248, 508, 1022, 1022, 990, 396, 0,
  0, 80, 248, 508, 508, 508, 508, 508, 0, 0,
  248, 248, 508, 508, 508, 508, 260, 0, 0, 0,
  508, 1022, 1022, 1022, 1022, 508, 248, 0, 0, 0,
  32, 32, 372, 248, 112, 112, 112, 112, 32, 0,
  112, 112, 112, 240, 120, 112, 112, 112, 112, 0,
  248, 508, 508, 508, 508, 248, 112, 32, 32, 0,
  0, 0, 396, 216, 248, 508, 112, 32, 32, 0);
const int[90] PIX_3 = int[90](
  0, 0, 0, 372, 508, 248, 0, 0, 0, 0,
  0, 0, 32, 112, 248, 508, 508, 396, 0, 0,
  0, 0, 80, 248, 248, 248, 248, 0, 0, 0,
  112, 112, 248, 248, 248, 0, 0, 0, 0, 0,
  248, 508, 508, 508, 508, 248, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  112, 248, 248, 248, 248, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
const int[90] PIX_S = int[90](
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 32, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 32, 0, 0, 260, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  626, 774, 774, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  508, 1022, 1022, 1022, 0, 0, 0, 0, 0, 248,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
const int[90] PIX_L = int[90](
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 4, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 4, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
const vec2 PIX_CELL = vec2(0.123, 0.134);
int pixOf(int c){ return c == 14 ? 0 : (c >= 64 && c <= 71 ? c - 63 : -1); }
ivec2 pixCell(vec2 xy){ return ivec2(floor(vec2(xy.x / PIX_CELL.x + 5.5, (xy.y + 0.62) / PIX_CELL.y))); }
bool pixBit(int row, ivec2 c){ return c.x >= 0 && c.x < 11 && c.y >= 0 && c.y < 10 && ((row >> c.x) & 1) == 1; }
float sdPix(int k, vec3 p){
  vec3 b = abs(p - vec3(0.0, 0.05, 0.0)) - vec3(0.6765, 0.67, 0.31);
  float bb = length(max(b, 0.0)) + min(max(b.x, max(b.y, b.z)), 0.0);
  if(bb > 0.14) return bb;
  ivec2 c = pixCell(p.xy);
  float d = 0.12;
  for(int dj = -1; dj <= 1; dj++) for(int di = -1; di <= 1; di++){
    ivec2 n = c + ivec2(di, dj);
    if(n.y < 0 || n.y > 9) continue;
    int row = k * 10 + n.y;
    if(!pixBit(PIX[row], n)) continue;
    float deep = PIX_CELL.x * (pixBit(PIX_3[row], n) ? 2.5 : (pixBit(PIX_2[row], n) ? 1.5 : 0.5));
    vec3 q = abs(vec3(p.xy - vec2((float(n.x) - 5.0) * PIX_CELL.x, -0.553 + float(n.y) * PIX_CELL.y), p.z)) - vec3(PIX_CELL * 0.5, deep);
    d = min(d, length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0));
  }
  return d - 0.015;
}

const vec4[37] GEM_F = vec4[37](
  vec4(0.9833, -0.1821, 0.0000, 0.5455), vec4(0.9006, 0.4347, 0.0000, 0.4515), vec4(0.5547, 0.8321, 0.0000, 0.5602),
  vec4(-0.8599, 0.5105, 0.0000, 0.5358), vec4(-0.9785, -0.2060, 0.0000, 0.4996), vec4(0.0000, 0.0000, 1.0000, 0.3200),
  vec4(0.6953, -0.1288, 0.7071, 0.4706), vec4(0.6953, -0.1288, -0.7071, 0.4706), vec4(0.6368, 0.3074, 0.7071, 0.3900),
  vec4(0.6368, 0.3074, -0.7071, 0.4041), vec4(0.3513, 0.5269, 0.7740, 0.4631), vec4(0.3922, 0.5883, -0.7071, 0.4810),
  vec4(-0.6080, 0.3610, 0.7071, 0.4637), vec4(-0.6080, 0.3610, -0.7071, 0.4637), vec4(-0.7314, -0.1540, 0.6644, 0.4664),
  vec4(-0.6919, -0.1457, -0.7071, 0.4381), vec4(-0.3994, -0.4993, 0.7689, 0.4657), vec4(0.3999, -0.5199, 0.7548, 0.4687),
  vec4(0.0000, 0.0000, -1.0000, 0.3000), vec4(0.9833, -0.1821, 0.0000, 0.5455), vec4(0.9006, 0.4347, 0.0000, 0.4515),
  vec4(0.5547, 0.8321, 0.0000, 0.5602), vec4(-0.8599, 0.5105, 0.0000, 0.5358), vec4(-0.9785, -0.2060, 0.0000, 0.4996),
  vec4(0.0000, 0.0000, 1.0000, 0.3200), vec4(0.7647, -0.1416, 0.6286, 0.5122), vec4(0.6953, -0.1288, -0.7071, 0.4706),
  vec4(0.6753, 0.3259, 0.6617, 0.4179), vec4(0.6368, 0.3074, -0.7071, 0.4041), vec4(0.3513, 0.5269, 0.7740, 0.4631),
  vec4(0.3922, 0.5883, -0.7071, 0.4810), vec4(0.4908, -0.0392, -0.3288, 1.0678), vec4(-0.6080, 0.3610, -0.7071, 0.4637),
  vec4(-0.7314, -0.1540, 0.6644, 0.5364), vec4(-0.6919, -0.1457, -0.7071, 0.4381), vec4(0.7000, -0.6000, 0.8500, 0.8000),
  vec4(0.0000, 0.0000, -1.0000, 0.3000));
const float[37] GEM_R = float[37](
  0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000,
  0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000, 0.000,
  0.000, 0.000, 0.000, 2.707, 0.000, 0.000, 0.000, -2.769, 0.000);
const float[37] GEM_T = float[37](
  -1.00, -1.00, -0.29, 0.45, -0.51, 0.00, -1.00, -1.00, -0.39, -1.00, 0.24, -1.00, 0.75, -0.73,
  0.05, -1.00, -0.64, -1.00, -1.00, -1.00, -1.00, -0.29, 0.45, -0.51, 0.00, -1.00, -1.00, -0.39,
  -1.00, 0.24, -1.00, 0.75, -0.73, 0.05, -1.00, -0.75, -1.00);
const ivec3[2] GEM_RANGE = ivec3[2](ivec3(0, 5, 19), ivec3(19, 24, 37));
const vec2[2] GEM_K = vec2[2](vec2(0.004, 0.004), vec2(0.004, 0.004));
float gemFacet(int i, vec3 p){
  vec4 f = GEM_F[i];
  float R = GEM_R[i];
  if(R == 0.0) return dot(p, f.xyz) - f.w;
  float s = length(p - f.xyz) - f.w;
  return R > 0.0 ? s : -s;
}
int gemOf(int c){ return c == 24 ? 0 : (c == 59 ? 1 : -1); }
float sdGem(int v, vec3 p){
  ivec3 r = GEM_RANGE[v];
  float d = -(p.y + 0.62);
  for(int i = r.x; i < r.y; i++) d = smax(d, gemFacet(i, p), GEM_K[v].x);
  for(int i = r.y; i < r.z; i++) d = smax(d, gemFacet(i, p), GEM_K[v].y);
  return d;
}
float gemFaceZ(int v, vec2 xy){
  ivec3 r = GEM_RANGE[v];
  float z = 1e3;
  for(int i = r.y; i < r.z; i++){
    vec4 f = GEM_F[i];
    float R = GEM_R[i];
    if(R == 0.0){
      if(f.z > 0.2) z = min(z, (f.w - dot(f.xy, xy)) / f.z);
    } else if(abs(R) > 2.2){
      vec2 o = xy - f.xy;
      float h = f.w * f.w - dot(o, o);
      if(R > 0.0) z = min(z, f.z + sqrt(max(h, 0.0)));
      else if(h > 0.0) z = min(z, f.z - sqrt(h));
    }
  }
  return z;
}
float gemTone(int v, vec3 q){
  ivec3 r = GEM_RANGE[v];
  float f1 = -1e3, f2 = -1e3, t1 = 0.0, t2 = 0.0;
  for(int i = r.x; i < r.z; i++){
    float f = gemFacet(i, q);
    if(f > f1){ f2 = f1; t2 = t1; f1 = f; t1 = GEM_T[i]; }
    else if(f > f2){ f2 = f; t2 = GEM_T[i]; }
  }
  return mix(t2, t1, clamp(0.5 + 0.5 * (f1 - f2) / (gPx * 1.2), 0.0, 1.0));
}

float faceZ(vec2 xy){
  if(gGem >= 0) return gemFaceZ(gGem, xy);
  float dy = xy.y - clamp(xy.y, gDome.x, gDome.y);
  float grow = gTaper * (gEye.y - xy.y);
  float R = gDome.z + grow;
  float z = gDome.w * sqrt(max(0.02, R * R - xy.x * xy.x - dy * dy));
  return mix(z, gSlab.y + grow, gSlab.x);
}
float prof(vec2 xz){
  if(gGem >= 0) return sdGem(gGem, vec3(xz.x, -0.15, xz.y));
  float c = length(vec2(xz.x, xz.y / gDome.w)) - (gDome.z - 0.005);
  return mix(c, sdRect(xz, gBox.xy) - gBox.z, gSlab.x);
}

vec3 toLocal(vec3 p){
  vec3 q = p - vec3(uOffset.x, -0.72 + uOffset.y, 0.0);
  q = uRot * q;
  q.y /= uScale.y;
  q.xz /= uScale.x;
  q.y -= 0.62;
  return q;
}

uniform Kit uKitA, uKitB;

float sdBolt(vec2 p){
  const vec2[6] v = vec2[6](vec2(0.10, 0.66), vec2(-0.52, -0.07), vec2(-0.03, -0.07), vec2(-0.10, -0.53), vec2(0.52, 0.20), vec2(0.03, 0.20));
  float d = dot(p - v[0], p - v[0]);
  float s = 1.0;
  for(int i = 0, j = 5; i < 6; j = i, i++){
    vec2 e = v[j] - v[i];
    vec2 w = p - v[i];
    vec2 b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
    d = min(d, dot(b, b));
    bvec3 c = bvec3(p.y >= v[i].y, p.y < v[j].y, e.x * w.y > e.y * w.x);
    if(all(c) || all(not(c))) s = -s;
  }
  return s * sqrt(d);
}

float sdStar5(vec2 p, float r, float rf){
  const vec2 k1 = vec2(0.809016994375, -0.587785252292);
  const vec2 k2 = vec2(-0.809016994375, -0.587785252292);
  p.x = abs(p.x);
  p -= 2.0 * max(dot(k1, p), 0.0) * k1;
  p -= 2.0 * max(dot(k2, p), 0.0) * k2;
  p.x = abs(p.x);
  p.y -= r;
  vec2 ba = rf * vec2(-k1.y, k1.x) - vec2(0.0, 1.0);
  float h = clamp(dot(p, ba) / dot(ba, ba), 0.0, r);
  return length(p - ba * h) * sign(p.y * ba.x - p.x * ba.y);
}

vec2 loose(vec2 xy, vec2 pivot, float side, float flop){
  return rot(-(uSway.x * side + uSway.y) * flop) * (xy - pivot) + pivot;
}

float gum(vec3 p){
  vec3 q = p; q.z /= 0.92;
  float d = sdCapY(q, -0.10, 0.10, 0.62);
  return smax(d, -(p.y + 0.62), 0.16) * 0.92;
}

float charBody(int c, vec3 p){
  float d;
  vec3 a = vec3(abs(p.x), p.y, p.z);
  float side = p.x < 0.0 ? -1.0 : 1.0;
  if(c == 6){
    d = sdBox(p - vec3(0.0, 0.02, 0.0), vec3(0.40, 0.42, 0.33), 0.20);
  } else if(c == 60){
    vec3 q = p; q.z /= 0.92;
    d = sdCapY(q, -0.50, 0.02, 0.62) * 0.92;
    float rad = length(p.xz);
    float amp = 0.11 * smoothstep(0.12, 0.50, rad);
    float hem = -0.51 + amp * cos(atan(p.z, p.x) * 6.0);
    float slope = 6.0 * amp / max(rad, 0.12) + 0.45;
    d = smax(d, -(p.y - hem) / sqrt(1.0 + slope * slope), 0.05);
  } else if(c == 11 || c == 54){
    d = sdBox(p - vec3(0.0, 0.03, 0.0), vec3(0.55, 0.60, 0.07), 0.05);
    d = smax(d, (p.x + p.y - 1.07) * 0.7071, 0.02);
  } else if(c == 12){
    vec3 q = p; q.z /= 0.85;
    d = sdCone(q, vec3(0.0, -0.08, 0.0), vec3(0.0, 0.26, 0.0), 0.58, 0.48);
    d = smax(d, -(p.y + 0.62), 0.14) * 0.85;
  } else if(c == 13){
    d = sdBox(p - vec3(0.0, 0.07, 0.0), vec3(0.24, 0.49, 0.02), 0.2);
  } else if(c == 15){
    vec2 w = vec2(sdStar5(p.xy - vec2(0.0, -0.02), 0.60, 0.58), abs(p.z) - 0.10);
    d = min(max(w.x, w.y), 0.0) + length(max(w, 0.0)) - 0.13;
  } else if(c == 17){
    float head = length(p - vec3(0.0, 0.22, 0.0)) - 0.50;
    float body = smax(sdEll(p - vec3(0.0, -0.30, 0.0), vec3(0.70, 0.36, 0.56)), -(p.y + 0.62), 0.08);
    d = smin(head, body, 0.07);
    vec3 e = vec3(loose(a.xy, vec2(0.60, -0.10), side, 0.5), a.z) - vec3(0.66, -0.20, 0.02);
    e.xy = rot(-0.12) * e.xy;
    d = smin(d, sdEll(e, vec3(0.13, 0.15, 0.25)), 0.07);
    d = smin(d, sdCone(p, vec3(0.0, -0.16, -0.46), vec3(0.0, 0.10, -0.68), 0.15, 0.03), 0.08);
  } else if(c == 19){
    float stem = smax(sdCone(p, vec3(0.0, -0.40, 0.0), vec3(0.0, 0.26, 0.0), 0.42, 0.36), -(p.y + 0.62), 0.12);
    float cap = smax(sdEll(p - vec3(0.0, 0.27, 0.0), vec3(0.72, 0.52, 0.64)), -(p.y - 0.31 + 0.32 * dot(p.xz, p.xz)) * 0.8, 0.09);
    d = smin(stem, cap, 0.03);
  } else if(gemOf(c) >= 0){
    d = sdGem(gemOf(c), p);
  } else if(c == 26){
    d = sdRoundCone(p - vec3(0.0, -0.06, 0.0), 0.55, 0.10, 0.71);
    d = smax(d, -(p.y + 0.62), 0.10);
  } else if(c == 28){
    d = sdBox(p - vec3(0.0, -0.06, 0.0), vec3(0.39), 0.17);
  } else if(c == 29){
    d = length(p - vec3(0.0, -0.02, 0.0)) - 0.60;
  } else if(c == 32){
    d = sdBox(p - vec3(0.0, -0.12, 0.0), vec3(0.46, 0.30, 0.26), 0.12);
  } else if(c == 33){
    d = length(p - vec3(0.0, -0.02, 0.0)) - 0.56;
  } else if(c == 35){
    d = sdBox(p - vec3(0.0, -0.02, 0.0), vec3(0.37, 0.50, 0.30), 0.06);
  } else if(c == 38){
    d = sdBox(p - vec3(0.0, 0.125, 0.0), vec3(0.50, 0.335, 0.05), 0.05);
  } else if(c == 40){
    d = sdBox(p - vec3(0.0, 0.35, 0.0), vec3(0.32, 0.17, 0.14), 0.08);
    d = min(d, sdBox(p - vec3(0.0, -0.29, 0.0), vec3(0.32, 0.13, 0.14), 0.08));
  } else if(c == 41){
    vec2 b = abs(p.xy - vec2(0.0, -0.03)) - vec2(0.32, 0.49);
    float face = length(max(b, 0.0)) + min(max(b.x, b.y), 0.0) - 0.05;
    vec2 w = vec2(smax(face, (p.x - p.y - 0.76) * 0.7071, 0.04), abs(p.z) - 0.10);
    d = min(max(w.x, w.y), 0.0) + length(max(w, 0.0)) - 0.05;
  } else if(c == 44){
    d = sdRoundCone(vec3(p.x, 0.14 - p.y, p.z), 0.50, 0.035, 0.72);
  } else if(c == 45){
    vec3 u = p - vec3(0.0, 0.13, 0.0);
    float s = 1.0 + 0.35 * u.y;
    u.xz /= s;
    d = sdBox(u, vec3(0.26, 0.28, 0.18), 0.12) * min(s, 1.0) * 0.9;
  } else if(c == 77){
    vec3 sp = p / 1.1;
    float e0 = sdEll(sp - vec3(0.02, -0.32, 0.0), vec3(0.62, 0.28, 0.62));
    float e1 = sdEll(sp - vec3(-0.36, -0.12, 0.0), vec3(0.26, 0.26, 0.60));
    float e2 = sdEll(sp - vec3(-0.08, 0.10, 0.0), vec3(0.32, 0.32, 0.62));
    float e3 = sdEll(sp - vec3(0.26, 0.12, 0.0), vec3(0.27, 0.27, 0.60));
    float e4 = sdEll(sp - vec3(0.48, -0.14, 0.0), vec3(0.22, 0.22, 0.58));
    float m = min(min(min(e0, e1), min(e2, e3)), e4);
    d = m - 0.03 * log(exp((m - e0) / 0.03) + exp((m - e1) / 0.03) + exp((m - e2) / 0.03) + exp((m - e3) / 0.03) + exp((m - e4) / 0.03));
    float floorCut = -(sp.y + 0.56);
    float hi = max(d, floorCut);
    d = (hi + 0.04 * log(exp((d - hi) / 0.04) + exp((floorCut - hi) / 0.04))) * 1.1;
    float front = sdEll(p - vec3(0.04, -0.10, 0.0), vec3(1.0, 1.0, 0.36));
    hi = max(d, front);
    d = hi + 0.035 * log(exp((d - hi) / 0.035) + exp((front - hi) / 0.035));
  } else if(c == 48){
    vec2 c2 = abs(p.xy - vec2(0.0, -0.025));
    float lobes = length(c2 - vec2(0.255)) - 0.25;
    lobes = smin(lobes, min(length(c2 - vec2(0.255, -0.255)), length(c2 - vec2(-0.255, 0.255))) - 0.25, 0.05);
    vec2 w = vec2(min(lobes, length(c2) - 0.20), abs(p.z) - 0.13);
    d = min(max(w.x, w.y), 0.0) + length(max(w, 0.0)) - 0.09;
  } else if(c == 49){
    vec2 w = vec2(sdHex(p.xy - vec2(0.0, -0.03), 0.44) - 0.06, abs(p.z) - 0.13);
    d = min(max(w.x, w.y), 0.0) + length(max(w, 0.0)) - 0.09;
  } else if(c == 62){
    d = puff(sdRhombus(p.xy - vec2(0.0, 0.04), vec2(0.42, 0.50)) - 0.08, p.z);
  } else if(c == 74){
    vec3 q = p - vec3(clamp(p.x, -0.26, 0.26), -0.06, 0.0);
    d = (length(vec3(q.xy, q.z / 0.8)) - 0.44) * 0.8;
  } else if(c == 50){
    vec2 w = vec2(sdTri(vec2(p.x, 0.08 - p.y), 0.50), abs(p.z) - 0.10);
    d = min(max(w.x, w.y), 0.0) + length(max(w, 0.0)) - 0.12;
  } else if(c == 53){
    d = smax(sdRoundCone(p - vec3(0.0, -0.22, 0.0), 0.50, 0.34, 0.50), -(p.y + 0.62), 0.12);
    vec3 e = vec3(loose(a.xy, vec2(0.44, 0.10), side, 0.8), a.z) - vec3(0.53, -0.16, 0.0);
    e.xy = rot(-0.30) * e.xy;
    d = smin(d, sdEll(e, vec3(0.09, 0.27, 0.17)), 0.05);
  } else if(c == 55){
    d = gum((p - vec3(0.0, -0.062, 0.0)) / 0.9) * 0.9;
    vec3 e = vec3(loose(a.xy, vec2(0.48, 0.30), side, 0.5), a.z) - vec3(0.60, 0.26, -0.08);
    e.xy = rot(-0.15) * e.xy;
    d = smin(d, sdEll(e, vec3(0.26, 0.36, 0.07)), 0.05);
    float trunk = sdCone(p, vec3(0.0, 0.02, 0.42), vec3(0.0, -0.36, 0.56), 0.17, 0.105);
    trunk = smin(trunk, sdCone(p, vec3(0.0, -0.36, 0.56), vec3(0.13, -0.50, 0.58), 0.105, 0.09), 0.04);
    trunk = smin(trunk, sdCone(p, vec3(0.13, -0.50, 0.58), vec3(0.25, -0.40, 0.58), 0.09, 0.07), 0.04);
    d = smin(d, trunk, 0.06);
    d = smin(d, sdCone(a, vec3(0.19, -0.14, 0.44), vec3(0.25, -0.30, 0.56), 0.055, 0.022), 0.02);
  } else if(c == 56){
    d = sdEll(p - vec3(0.0, 0.16, 0.0), vec3(0.52, 0.50, 0.50));
    float sector = 0.7853982;
    float ang = mod(atan(p.z, p.x), sector) - sector * 0.5;
    float len = length(p.xz);
    vec3 t = vec3(len * cos(ang), p.y, len * sin(ang));
    float arm = sdCone(t, vec3(0.20, -0.20, 0.0), vec3(0.50, -0.50, 0.0), 0.17, 0.11);
    arm = smin(arm, sdCone(t, vec3(0.50, -0.50, 0.0), vec3(0.66, -0.38, 0.0), 0.11, 0.075), 0.04);
    d = smin(d, arm, 0.09);
  } else if(c == 63){
    vec3 q = p - vec3(0.0, -0.02, 0.0); q.z /= 0.9;
    d = smin(sdCyl(q, 0.70, 0.20, 0.17), sdEll(q, vec3(0.56, 0.27, 0.56)), 0.06) * 0.9;
  } else if(pixOf(c) >= 0){
    d = sdPix(pixOf(c), p);
  } else if(c == 22){
    vec2 w = vec2(sdBolt(p.xy), abs(p.z) - 0.11);
    d = min(max(w.x, w.y), 0.0) + length(max(w, 0.0)) - 0.09;
  } else {
    d = gum(p);
  }
  if(c == 2){
    d = smin(d, sdEll(a - vec3(0.43, 0.60, 0.0), vec3(0.2, 0.2, 0.12)), 0.04);
  }
  if(c == 58){
    d = smin(d, length(p - vec3(0.0, -0.03, 0.54)) - 0.12, 0.08);
    for(int i = 0; i < 5; i++){
      float an = 1.5708 - float(i) * 0.50;
      vec2 dir = vec2(cos(an), sin(an));
      vec3 o = vec3(dir * 0.50 + vec2(0.0, 0.05), 0.0);
      d = smin(d, sdCone(a, o, o + vec3(dir * 0.30, 0.0), 0.15, 0.03), 0.04);
    }
    for(int i = 0; i < 3; i++){
      float an = 1.40 - float(i) * 0.46;
      vec2 dir = vec2(cos(an), sin(an));
      vec3 o = vec3(dir * 0.46 + vec2(0.0, 0.10), 0.30);
      d = smin(d, sdCone(a, o, o + vec3(dir * 0.24, 0.16), 0.13, 0.03), 0.04);
    }
  }
  if(c == 47){
    d = smin(d, sdCone(a, vec3(0.30, 0.52, 0.0), vec3(0.42, 0.80, 0.0), 0.13, 0.025), 0.06);
  }
  return d;
}

vec2 charExtra(int c, vec3 p, float w){
  vec2 r = vec2(1e3, 0.0);
  vec3 a = vec3(abs(p.x), p.y, p.z);
  if(c == 4){
    float side = p.x < 0.0 ? -1.0 : 1.0;
    vec2 hung = rot(-(uSway.x * side - uSway.y) * 1.7) * (a.xy - vec2(0.60, 0.38)) + vec2(0.60, 0.38);
    vec3 e = vec3(hung, a.z) - vec3(0.61, 0.10, 0.10);
    e.xy = rot(0.14) * e.xy;
    r = U(r, vec2(sdEll(e, vec3(0.115, 0.29, 0.2) * w), 1.0));
  } else if(c == 12){
    vec3 t = p; t.xy = rot(-uSway.x * 1.6) * (t.xy - vec2(0.0, 0.70)) + vec2(0.0, 0.70);
    r = U(r, vec2(sdTorZ(t - vec3(0.0, 0.80, 0.0), 0.09 * w, 0.028 * w), 1.0));
  } else if(c == 47){
    r = U(r, vec2(sdCone(p, vec3(0.0, 0.03, 0.56), vec3(0.0, -0.07, 0.60), 0.07 * w, 0.015), 2.0));
    r = U(r, vec2(sdEll(a - vec3(0.21, -0.60, 0.30), vec3(0.14, 0.05, 0.19) * w), 1.0));
  } else if(c == 53){
    r = U(r, vec2(sdEll(p - vec3(0.0, 0.17, 0.33), vec3(0.12, 0.05, 0.11) * w), 1.0));
    r = U(r, vec2(sdEll(a - vec3(0.25, -0.59, 0.30), vec3(0.19, 0.055, 0.24) * w), 1.0));
  } else if(c == 17){
    vec3 b = p - vec3(0.0, 0.09, 0.44); b.yz = rot(-0.12) * b.yz;
    float upper = sdEll(b - vec3(0.0, 0.03, 0.05), vec3(0.28, 0.085, 0.23) * w);
    float lower = sdEll(b - vec3(0.0, -0.06, 0.02), vec3(0.22, 0.06, 0.18) * w);
    r = U(r, vec2(min(upper, lower), 1.0));
  } else if(c == 32){
    r = U(r, vec2(sdBox(a - vec3(0.36, -0.58, 0.0), vec3(0.08, 0.03, 0.16) * w, 0.012), 1.0));
    vec3 t = vec3(loose(a.xy, vec2(0.0, 0.30), p.x < 0.0 ? -1.0 : 1.0, 1.2), a.z);
    vec3 tip = vec3(0.03 + 0.21 * w, 0.30 + 0.30 * w, 0.0);
    r = U(r, vec2(sdCap(t, vec3(0.03, 0.30, 0.0), tip, 0.02), 1.0));
    r = U(r, vec2(length(t - tip) - 0.04 * w, 1.0));
    r = U(r, vec2(sdEll(p - vec3(0.0, 0.31, 0.0), vec3(0.09, 0.04, 0.07) * w), 1.0));
  } else if(c == 33){
    r = U(r, vec2(sdCyl(p - vec3(0.0, -0.55, 0.0), 0.42 * w, 0.07, 0.03), 1.0));
    vec3 s = a - vec3(0.555, 0.0, 0.0);
    r = U(r, vec2(sdCyl(vec3(s.y, s.x, s.z), 0.13 * w, 0.035, 0.02), 1.0));
  } else if(c == 35){
    r = U(r, vec2(sdBox(p - vec3(0.0, -0.595, -0.02), vec3(0.36, 0.02, 0.30) * w, 0.008), 1.0));
  } else if(c == 38){
    r = U(r, vec2(smax(sdEll(p - vec3(0.0, -0.62, 0.0), vec3(0.28, 0.22, 0.28) * w), -(p.y + 0.62), 0.02), 1.0));
    r = U(r, vec2(sdCap(p, vec3(0.0, -0.44, 0.0), vec3(0.0, -0.22, 0.0), 0.04 * w), 1.0));
  } else if(c == 40){
    r = U(r, vec2(sdCyl(p - vec3(0.0, 0.01, 0.0), 0.07 * w, 0.11, 0.01), 1.0));
    vec3 t = a - vec3(0.50, -0.45, 0.0);
    float belt = length(vec2(max(abs(t.z) - 0.22, 0.0), t.y)) - 0.15 * w;
    belt += 0.008 * cos((abs(t.z) > 0.22 ? t.y : t.z) * 52.0);
    vec2 tv = vec2(belt, abs(t.x) - 0.10 * w);
    r = U(r, vec2(min(max(tv.x, tv.y), 0.0) + length(max(tv, 0.0)) - 0.02, 1.0));
  } else if(c == 63){
    r = U(r, vec2(length(p - vec3(0.0, 0.22, 0.0)) - 0.21 * w, 1.0));
    vec3 t = p; t.xy = rot(-uSway.x * 1.6) * (t.xy - vec2(0.0, 0.42)) + vec2(0.0, 0.42);
    r = U(r, vec2(sdCap(t, vec3(0.0, 0.40, 0.0), vec3(0.0, 0.40 + 0.13 * w, 0.0), 0.018), 1.0));
    r = U(r, vec2(length(t - vec3(0.0, 0.42 + 0.13 * w, 0.0)) - 0.05 * w, 1.0));
    r = U(r, vec2(sdCyl(p - vec3(0.0, -0.30, 0.0), 0.20 * w, 0.035, 0.025), 1.0));
  } else if(c == 44){
    r = U(r, vec2(sdCyl(p - vec3(0.0, 0.68, 0.0), 0.055 * w, 0.07, 0.03), 1.0));
  } else if(c == 45){
    vec3 wp = p - vec3(0.0, -0.38, 0.0); wp.xz = rot(0.6) * wp.xz;
    vec3 wa = vec3(abs(wp.x), wp.y, wp.z);
    r = U(r, vec2(length(vec2(length(wp.yz) - 0.165 * w, wp.x)) - 0.075 * w, 2.0));
    r = U(r, vec2(sdCyl(vec3(wp.z, wp.x, wp.y), 0.13 * w, 0.045, 0.02), 1.0));
    r = U(r, vec2(sdCap(wa, vec3(0.105, 0.0, 0.0), vec3(0.105, 0.30, 0.0), 0.03 * w), 1.0));
  } else if(c == 6){
    vec3 t = p; t.xy = rot(-uSway.x * 2.2) * (t.xy - vec2(-0.25, 0.60)) + vec2(-0.25, 0.60);
    r = U(r, vec2(sdCap(t, vec3(-0.25, 0.60, 0.0), vec3(-0.25, 0.60 + 0.2 * w, 0.0), 0.028), 1.0));
    r = U(r, vec2(length(t - vec3(-0.25, 0.60 + 0.25 * w, 0.0)) - 0.075 * w, 0.0));
    r = U(r, vec2(sdBox(a - vec3(0.62, 0.02, 0.0), vec3(0.03, 0.1, 0.1) * w, 0.03 * w), 1.0));
  }
  return r;
}

float sdN8n(vec2 p){
  p = abs(p);
  float line = length(vec2(max(p.x - 57.0, 0.0), p.y)) - 3.0;
  float bars = length(vec2(p.x > 18.0 ? p.x - 36.0 : p.x, max(p.y - 21.0, 0.0))) - 3.0;
  return smin(line, bars, 11.0);
}

vec4 capFit(int c){
  if(c == 26) return vec4(0.0, 0.57, 0.72, 0.0);
  if(c == 15) return vec4(0.0, 0.52, 0.66, 0.0);
  if(c == 22) return vec4(-0.03, 0.50, 0.68, 0.0);
  if(c == 48) return vec4(0.0, 0.52, 0.90, 0.0);
  if(c == 77) return vec4(0.08, 0.44, 0.92, 0.0);
  if(c == 74) return vec4(0.0, 0.49, 0.72, 0.0);
  return vec4(0.0);
}

float capCut(vec3 q){
  vec4 fit = capFit(uCA);
  if(fit.z == 0.0) return -1e3;
  return ((rot(fit.w) * (q.xy - fit.xy)).y + 0.10 * fit.z);
}

vec2 headAcc(vec3 q, float body){
  vec2 r = vec2(1e3, 2.0);
  if(uHead == 9){
    float yb = gEye.y + 0.25 + (uCA == 15 ? 0.12 : uCA == 50 ? -0.06 : 0.0);
    float band = smax(abs(body - 0.012) - 0.022, abs(q.y - yb) - 0.055, 0.018);
    vec2 ax = vec2(q.x - gHeadX, q.z);
    float rxz = length(ax);
    vec2 dir = vec2(0.985, -0.17);
    float round_ = rxz * acos(clamp(dot(ax / max(rxz, 1e-3), dir), -1.0, 1.0));
    float knot = smax(abs(body - 0.035) - 0.055, length(vec2(q.y - yb, round_)) - 0.085, 0.03);
    float reach = gHeadX + gEar.x;
    vec3 t = q; t.xy = loose(q.xy, vec2(reach * 0.9, yb), 1.0, 1.2);
    t = vec3(t.x, t.y, (t.z + 0.09) * 2.6);
    vec3 tie = vec3(reach + 0.05, yb, 0.0);
    float tails = sdCone(t, vec3(gHeadX + 0.12, yb, 0.0), tie, 0.035, 0.04);
    tails = min(tails, sdCone(t, tie, vec3(reach + 0.22, yb - 0.28, 0.0), 0.035, 0.055));
    tails = min(tails, sdCone(t, tie, vec3(reach + 0.09, yb - 0.37, 0.0), 0.035, 0.055)) / 2.6;
    return vec2(min(min(band, knot), tails), 2.0);
  }
  if(uHead == 6){
    vec3 s = q - vec3(gPhones.x, gEar.y, 0.0);
    float ear = gPhones.y;
    if(uCA == 26) s.yz = rot(-0.4) * s.yz;
    if(uCA == 15) s.yz = rot(-0.3) * s.yz;
    if(uCA == 22){
      s = q - vec3(0.0, 0.065, 0.0);
      s.xy = rot(0.254) * s.xy;
      s.yz = rot(-0.35) * s.yz;
      ear = 0.56;
    }
    float band = (length(vec2((length(s.xy) - (ear + 0.11)) / 0.05, s.z / 0.085)) - 1.0) * 0.05;
    band = smax(band, -s.y, 0.03);
    vec3 c = vec3(abs(s.x) - (ear + 0.07), s.y + 0.03, s.z);
    float cup = sdCyl(vec3(c.y, c.x, c.z), 0.21, 0.095, 0.07);
    return vec2(smin(band, cup, 0.03), 2.0);
  }
  if(uHead == 2){
    float rim = gEye.y + 0.19 + (uCA == 15 ? 0.12 : uCA == 77 ? 0.16 : 0.0);
    float knit = smax(abs(body - 0.03) - 0.035, rim - q.y, 0.02);
    float cuff = smax(abs(body - 0.045) - 0.05, abs(q.y - rim - 0.05) - 0.055, 0.02);
    float bob = length(q - vec3(gTop.x, gTop.y + 0.06, 0.0)) - 0.1;
    return vec2(min(min(knit, cuff), bob), 2.0);
  }
  if(uHead == 10){
    vec3 l = (q - vec3(gHeadX - gEar.x - 0.06, gEar.y + 0.17, 0.05)) / 1.4;
    l.yz = rot(0.50) * l.yz;
    l.xy = rot(0.10) * l.xy;
    l.y = -l.y;
    r = vec2(sdCyl(l - vec3(0.0, 0.010, 0.0), 0.036, 0.120, 0.006), 11.0);
    r = U(r, vec2(sdCyl(l - vec3(0.0, 0.153, 0.0), 0.040, 0.024, 0.006), 13.0));
    r = U(r, vec2(sdCyl(l - vec3(0.0, 0.204, 0.0), 0.036, 0.030, 0.014), 12.0));
    r = U(r, vec2(sdCone(l, vec3(0.0, -0.110, 0.0), vec3(0.0, -0.185, 0.0), 0.036, 0.012), 14.0));
    r = U(r, vec2(sdCone(l, vec3(0.0, -0.182, 0.0), vec3(0.0, -0.222, 0.0), 0.013, 0.003), 9.0));
    r.x *= 1.4;
    return r;
  }
  float scale = gHat.y;
  vec3 h = (q - vec3(gHeadX, gHat.x, 0.0)) / scale;
  vec4 fit = capFit(uCA);
  if(uHead == 1 && fit.z > 0.0){
    scale = fit.z;
    h = (q - vec3(fit.xy, 0.0)) / scale;
    h.xy = rot(fit.w) * h.xy;
    if(uCA == 48) h.x /= 1.25;
  }
  h.xy = rot(-uSway.x * 0.4) * h.xy;
  vec3 hs = h - vec3(0.0, -0.62, 0.0); hs.z /= 0.92;
  float skull = length(hs);
  if(uHead == 1){
    vec3 c = h - vec3(0.0, -0.62, 0.0);
    c.xz = rot(0.62) * c.xz;
    c.yz = rot(-0.10) * c.yz;
    vec3 cd = c - vec3(0.0, 0.38, 0.0); cd.z -= 0.05 * cd.y;
    vec2 cp = vec2(length(cd.xz) / 0.55, abs(cd.y) / 0.365);
    float dome = (pow(pow(cp.x, 2.4) + pow(cp.y, 2.4), 1.0 / 2.4) - 1.0) * 0.365;
    float crown = smax(dome, -cd.y, 0.03);
    vec3 b = c - vec3(0.0, 0.395, 0.53);
    b.yz = rot(0.30) * b.yz;
    b.y += 0.375 * b.x * b.x;
    vec2 bd = vec2((length((b.xz + vec2(0.0, 0.28)) / vec2(0.47, 0.70)) - 1.0) * 0.47 + 0.03, abs(b.y) - 0.012);
    float bill = min(max(bd.x, bd.y), 0.0) + length(max(bd, 0.0)) - 0.03;
    bill = smax(bill, 0.20 - c.z, 0.03);
    r = vec2(smin(crown, bill, 0.012), 2.0);
    r = U(r, vec2(sdEll(cd - vec3(0.0, 0.38, 0.0), vec3(0.07, 0.045, 0.07)), 2.0));
    float badge = max(abs(dome - 0.002) - 0.012, sdN8n(vec2(atan(cd.x, cd.z) * 0.55, cd.y - 0.16) / 0.0031) * 0.0031);
    r = U(r, vec2(max(badge, -c.z), 3.0));
  }
  r.x *= scale;
  return r;
}

float sdSlab(float outline, float z, float deep, float rd){
  vec2 w = vec2(outline, abs(z) - deep) + rd;
  return min(max(w.x, w.y), 0.0) + length(max(w, 0.0)) - rd;
}

vec2 faceAcc(vec3 q){
  q.x -= gHeadX;
  vec2 r = vec2(1e3, 6.0);
  vec3 e = vec3(abs(q.x), q.y, q.z) - gEye;
  e.xz = rot(-gEyeTilt) * e.xz;
  float fz = faceZ(vec2(0.0, gEye.y));
  if(uFace == 2){
    vec2 s = e.xy / vec2(1.0, 0.82);
    float lens = max(pow(pow(abs(s.x), 4.0) + pow(abs(s.y), 4.0), 0.25) - 0.135, abs(e.z - 0.03) - 0.022);
    float br = sdCap(q, vec3(-gEye.x, gEye.y + 0.04, fz + 0.02), vec3(gEye.x, gEye.y + 0.04, fz + 0.02), 0.022);
    r.x = min(lens, br) * 0.8;
  } else if(uFace == 10){
    float ring = length(e.xy) - 0.15;
    float rim = max(abs(ring) - 0.028, abs(e.z - 0.02) - 0.075) - 0.008;
    float lens = max(ring + 0.02, abs(e.z - 0.02) - 0.078);
    float bridge = sdCap(q, vec3(-(gEye.x - 0.13), gEye.y, fz + 0.045), vec3(gEye.x - 0.13, gEye.y, fz + 0.045), 0.03);
    float strap = length(vec2(prof(q.xz), (q.y - gEye.y - 0.01) * 0.55)) - 0.022;
    r = U(vec2(min(rim, min(bridge, strap)), 6.0), vec2(lens, 8.0));
  } else if(uFace == 14){
    float unit = 0.205 * clamp((gEye.x - 0.035) / 0.19, 0.7, 1.0);
    vec2 t = rot(0.20) * ((e.xy - vec2(0.02, 0.0)) / unit);
    float leaf = smax(length(t - vec2(0.0, -0.98)) - 1.40, length(t - vec2(0.0, 0.50)) - 1.12, 0.10);
    float mid = -gEye.x / unit;
    vec2 f = e.xy / unit;
    float outer = smin(leaf - 0.15, sdRect(f - vec2(mid, -0.12), vec2(max(-mid - 0.9, 0.0) + 0.10, 0.07)) - 0.07, 0.22) * unit;
    float hole = leaf * unit;
    float frame = sdSlab(max(outer, -hole), e.z - 0.035, 0.030, 0.012);
    r.x = min(frame, sdSlab(hole - 0.004, e.z - 0.030, 0.022, 0.006)) * 0.8;
  }
  return r;
}

vec2 bodyAcc(vec3 q){
  vec2 r = vec2(1e3, 6.0);
  if(uBody == 1){
    vec3 b = vec3(abs(q.x - gHeadX), q.y - gTie.x, q.z - gTie.y - 0.035);
    vec3 f = vec3(b.xy, b.z * 1.7) / 1.18;
    float wing = smax(sdCone(f, vec3(0.03, 0.0, 0.0), vec3(0.21, 0.0, -0.05), 0.03, 0.105), f.x - 0.255, 0.025) * 1.18 / 1.7;
    r = vec2(min(wing, length(b) - 0.055), 6.0);
  }
  return r;
}

vec2 map(vec3 p){
  vec3 q = toLocal(p);
  float db = charBody(uCA, q);
  if(uMorph > 0.001) db = mix(db, charBody(uCB, q), uMorph);
  if(uHead == 1) db = smax(db, capCut(q), 0.06);
  vec2 r = vec2(db, 0.0);
  if(uProbe == 1) return r;
  if(uMorph < 0.98) r = U(r, charExtra(uCA, q, 1.0 - uMorph));
  if(uMorph > 0.02) r = U(r, charExtra(uCB, q, uMorph));

  if(uFace != 2 && uFace < 12){
    float fx = q.x - gHeadX;
    vec3 e = vec3(abs(fx), q.y, q.z) - gEye;
    e.xz = rot(-gEyeTilt) * e.xz;
    e.xy -= vec2(uEye.x * 0.035 * (fx < 0.0 ? -1.0 : 1.0), uEye.y * 0.03);
    if(uFace == 10) e.z -= 0.098;
    float R = 0.078 * uEyeScale * gEyeShape.z;
    float am = abs(uMood);
    float open = fx < 0.0 ? uEye.z : uEye.w;
    vec3 eb = e; eb.xy = rot(gEyeShape.y) * eb.xy;
    float ball = sdEll(eb, vec3(R, R * gEyeShape.x * max(open * (1.0 - am), 0.07), R * 0.55));
    if(gSquare > 0.5) ball = sdBox(eb, vec3(R, R * max(open * (1.0 - am), 0.07), R * 0.45) * 0.84, 0.008);
    float de = ball;
    if(am > 0.35){
      vec3 t = e; t.y = t.y * sign(uMood) + R * 0.45;
      float arc = length(vec2(length(t.xy) - R * 1.05, t.z)) - 0.027 * gEyeShape.z * smoothstep(0.35, 1.0, am);
      arc = max(arc, -t.y + R * 0.3);
      de = am > 0.7 ? arc : min(ball, arc);
    }
    r = U(r, vec2(de, 5.0));
  }
  if(uHead > 0){
    vec2 hat = headAcc(q, db);
    if(hat.y < 8.5) hat.y = hat.y < 2.5 ? 9.0 : 10.0;
    r = U(r, hat);
  }
  if(uFace > 0) r = U(r, faceAcc(q));
  if(uBody == 1) r = U(r, bodyAcc(q));

  return r;
}

vec3 paintChar(int c, vec3 q){
  vec3 col = uBase;
  vec3 a = vec3(abs(q.x), q.y, q.z);
  float front = step(0.0, q.z);
  if(c == 2){
    col = mix(col, uShade, aa(length(a.xy - vec2(0.43, 0.60)) - 0.10) * front);
    col = mix(col, mix(uBase, uLight, 0.5), aa((length((q.xy - vec2(0.0, -0.05)) / vec2(0.2, 0.15)) - 1.0) * 0.15) * front);
    col = mix(col, uLine, aa((length((q.xy - vec2(0.0, 0.01)) / vec2(0.068, 0.048)) - 1.0) * 0.05) * front);
  } else if(c == 4){
    col = mix(col, uLine, aa((length((q.xy - vec2(0.0, -0.02)) / vec2(0.078, 0.058)) - 1.0) * 0.06) * front);
  } else if(c == 6){
    vec2 d = abs(q.xy - vec2(0.0, 0.07)) - vec2(0.23, 0.03);
    float visor = length(max(d, 0.0)) + min(max(d.x, d.y), 0.0) - 0.19;
    col = mix(col, uLine, aa(visor) * step(0.3, q.z));
  } else if(c == 11){
    col = mix(col, uShade, aa(sdRect(q.xy - vec2(-0.05, 0.57), vec2(0.30, 0.23))) * front);
    col = mix(col, uBase, aa(sdRect(q.xy - vec2(0.08, 0.54), vec2(0.05, 0.11)) - 0.012) * front);
    col = mix(col, uLight, aa(sdRect(q.xy - vec2(0.0, -0.27), vec2(0.42, 0.19)) - 0.02) * front);
  } else if(c == 12){
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, 0.16), vec2(0.20, 0.10)) - 0.16) * step(0.2, q.z));
    float btn = min(length(vec2(a.x - 0.23, q.y + 0.33)), length(q.xy - vec2(0.0, -0.40))) - 0.06;
    col = mix(col, uShade, aa(btn) * front);
  } else if(c == 13){
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, 0.395), vec2(0.27, 0.16)) - 0.05) * front);
    float row = clamp(floor((q.y + 0.275) / 0.153 + 0.5), -1.0, 1.0);
    vec2 key = vec2(a.x > 0.115 ? a.x - 0.23 : a.x, q.y + 0.275 - row * 0.153);
    float keys = min(sdRect(q.xy - vec2(0.0, 0.01), vec2(0.10, 0.012)), sdRect(key, vec2(0.045, 0.013))) - 0.034;
    col = mix(col, uShade, aa(keys) * front);
  } else if(c == 32){
    float f = step(0.2, q.z);
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, -0.06), vec2(0.34, 0.18)) - 0.10) * f);
    float knobs = min(length(q.xy - vec2(0.34, -0.44)), length(q.xy - vec2(0.46, -0.44))) - 0.04;
    knobs = min(knobs, sdRect(q.xy - vec2(-0.36, -0.44), vec2(0.10, 0.004)) - 0.012);
    col = mix(col, uShade, aa(knobs) * f);
  } else if(c == 33){
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, 0.02), vec2(0.20, 0.10)) - 0.20) * step(0.25, q.z));
  } else if(c == 35){
    float f = step(0.2, q.z);
    col = mix(col, uShade, aa(sdRect(q.xy - vec2(0.0, 0.17), vec2(0.30, 0.22)) - 0.07) * f);
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, 0.17), vec2(0.27, 0.19)) - 0.05) * f);
    col = mix(col, uShade, aa(sdRect(q.xy - vec2(0.17, -0.33), vec2(0.13, 0.0)) - 0.016) * f);
  } else if(c == 38){
    float f = step(0.05, q.z);
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, 0.16), vec2(0.42, 0.23)) - 0.03) * f);
    col = mix(col, uShade, aa(length(q.xy - vec2(0.0, -0.18)) - 0.025) * f);
  } else if(c == 40){
    float f = step(0.1, q.z);
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, 0.35), vec2(0.24, 0.09)) - 0.10) * f);
    col = mix(col, uShade, aa(sdRect(q.xy - vec2(0.0, -0.31), vec2(0.14, 0.0)) - 0.016) * f);
  } else if(c == 41){
    float f = step(0.1, q.z);
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, 0.24), vec2(0.245, 0.16)) - 0.03) * f);
    vec2 dp = abs(q.xy - vec2(-0.20, -0.22));
    float pad = min(sdRect(dp, vec2(0.085, 0.022)), sdRect(dp, vec2(0.022, 0.085))) - 0.012;
    float btn = min(length(q.xy - vec2(0.12, -0.25)), length(q.xy - vec2(0.26, -0.18))) - 0.052;
    col = mix(col, uShade, aa(min(pad, btn)) * f);
  } else if(c == 63){
    col = mix(col, uShade, aa(abs(q.y + 0.02) - 0.022) * step(0.55, length(vec2(q.x, q.z / 0.9))));
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, -0.02), vec2(0.28, 0.0)) - 0.125) * step(0.2, q.z));
  } else if(pixOf(c) >= 0){
    ivec2 cell = pixCell(q.xy);
    int row = pixOf(c) * 10 + clamp(cell.y, 0, 9);
    if(pixBit(PIX_S[row], cell)) col = uShade;
    else if(pixBit(PIX_L[row], cell)) col = mix(uBase, uLight, 0.5);
  } else if(c == 44){
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, 0.16), vec2(0.17, 0.07)) - 0.17) * step(0.22, q.z));
    col = mix(col, uShade, aa(abs(q.y + 0.30) - 0.035));
  } else if(c == 45){
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, 0.24), vec2(0.22, 0.05)) - 0.13) * step(0.15, q.z));
  } else if(c == 47){
    col = mix(col, uShade, aa((length((a.xy - vec2(0.62, -0.20)) / vec2(0.24, 0.40)) - 1.0) * 0.24));
    float disc = length(a.xy - vec2(0.21, 0.15)) - 0.25;
    float belly = (length((q.xy - vec2(0.0, -0.36)) / vec2(0.30, 0.24)) - 1.0) * 0.24;
    col = mix(col, mix(uBase, uLight, 0.5), aa(min(disc, belly)) * front);
  } else if(c == 53){
    float belly = (length((q.xy - vec2(0.0, -0.26)) / vec2(0.36, 0.37)) - 1.0) * 0.36;
    float eyes = length(a.xy - vec2(0.12, 0.30)) - 0.15;
    col = mix(col, mix(uBase, uLight, 0.5), aa(min(belly, eyes)) * front);
  } else if(c == 54){
    col = mix(col, uShade, aa(sdRect(q.xy - vec2(-0.05, 0.57), vec2(0.30, 0.23))) * front);
    col = mix(col, uBase, aa(sdRect(q.xy - vec2(0.08, 0.54), vec2(0.05, 0.11)) - 0.012) * front);
    col = mix(col, uLine, aa(sdRect(q.xy - vec2(0.0, -0.19), vec2(0.40, 0.28)) - 0.03) * front);
  } else if(c == 55){
    vec3 lt = mix(uBase, uLight, 0.5);
    col = mix(col, lt, aa((length((a.xy - vec2(0.68, 0.27)) / vec2(0.13, 0.24)) - 1.0) * 0.13) * step(0.575, a.x) * step(-0.10, q.z));
    col = mix(col, lt, step(sdCone(a, vec3(0.19, -0.14, 0.44), vec3(0.25, -0.30, 0.56), 0.055, 0.022), 0.012));
    float crease = abs(mod(q.y + 0.03, 0.10) - 0.05) - 0.008;
    col = mix(col, uShade, aa(crease) * step(0.52, q.z) * step(abs(q.x), 0.15) * step(q.y, -0.05) * step(-0.36, q.y));
  } else if(c == 56){
    float spots = min(length(q - vec3(-0.22, 0.50, 0.34)) - 0.085, min(length(q - vec3(0.05, 0.56, 0.30)) - 0.06, length(q - vec3(0.27, 0.44, 0.36)) - 0.07));
    col = mix(col, mix(uBase, uLight, 0.5), aa(spots));
  } else if(c == 58){
    col = mix(col, mix(uBase, uLight, 0.5), aa((length((q.xy - vec2(0.0, -0.14)) / vec2(0.46, 0.44)) - 1.0) * 0.44) * step(0.2, q.z));
    col = mix(col, uLine, aa((length((q.xy - vec2(0.0, -0.02)) / vec2(0.06, 0.045)) - 1.0) * 0.045) * step(0.6, q.z));
  } else if(c == 19){
    float brim = q.y - 0.34 + 0.32 * dot(q.xz, q.xz);
    float under = aa(brim);
    col = mix(col, uShade, under);
    col = mix(col, mix(uBase, uLight, 0.86), aa(max(q.y - 0.30, length(q.xz) - 0.445)));
    vec3 n = q - vec3(0.0, 0.27, 0.0);
    float spots = length(n - vec3(-0.30, 0.34, 0.44)) - 0.15;
    spots = min(spots, length(n - vec3(0.24, 0.20, 0.55)) - 0.10);
    spots = min(spots, length(n - vec3(0.56, 0.24, 0.20)) - 0.13);
    spots = min(spots, length(n - vec3(-0.56, 0.27, 0.14)) - 0.10);
    spots = min(spots, length(n - vec3(0.10, 0.51, 0.05)) - 0.12);
    spots = min(spots, length(n - vec3(-0.25, 0.28, -0.45)) - 0.15);
    spots = min(spots, length(n - vec3(0.40, 0.22, -0.40)) - 0.13);
    col = mix(col, uLight, aa(spots) * (1.0 - under));
  } else if(gemOf(c) >= 0){
    float t = gemTone(gemOf(c), q);
    col = t > 0.0 ? mix(col, uLight, t * 0.62) : mix(col, uShade, smoothstep(0.0, 0.5, -t)) * mix(1.0, 0.62, smoothstep(0.35, 1.0, -t));
  }
  return col;
}

vec3 paintBody(vec3 q){
  vec3 col = paintChar(uCA, q);
  if(uMorph > 0.001) col = mix(col, paintChar(uCB, q), uMorph);
  return col;
}

vec3 calcNormal(vec3 p){
  const vec2 e = vec2(0.0015, -0.0015);
  return normalize(e.xyy * map(p + e.xyy).x + e.yyx * map(p + e.yyx).x + e.yxy * map(p + e.yxy).x + e.xxx * map(p + e.xxx).x);
}
float softShadow(vec3 ro, vec3 rd){
  float res = 1.0, t = 0.03;
  for(int i = 0; i < 14 + uLoop; i++){
    float h = map(ro + rd * t).x;
    res = min(res, 9.0 * h / t);
    t += clamp(h, 0.03, 0.2);
    if(res < 0.01 || t > 2.2) break;
  }
  return clamp(res, 0.0, 1.0);
}
float calcAO(vec3 p, vec3 n){
  float occ = 0.0, sca = 1.0;
  for(int i = 1; i <= 4 + uLoop; i++){
    float h = 0.035 * float(i);
    occ += (h - map(p + n * h).x) * sca;
    sca *= 0.7;
  }
  return clamp(1.0 - 2.4 * occ, 0.0, 1.0);
}

vec3 shade(vec3 p, vec3 rd, float m){
  vec3 nor = calcNormal(p);
  vec3 q = toLocal(p);
  vec3 alb; float gloss = 0.10; float sp = 16.0;
  if(m < 0.5){
    alb = paintBody(q);
    if(gGem >= 0){ gloss = 0.26; sp = 46.0; }
  }
  else if(m < 1.5) alb = uShade;
  else if(m < 2.5){ alb = uLine; gloss = 0.22; sp = 36.0; }
  else if(m < 3.5) alb = uOnLine;
  else if(m < 5.5){ alb = mix(uLine, uOnLine, gVisor); gloss = 0.4; sp = 30.0; }
  else if(m < 6.5){ alb = mix(uLine, uOnLine, gVisor); gloss = 0.22; sp = 36.0; }
  else if(m < 8.5) alb = mix(uOnLine, uLine, gVisor);
  else if(m < 9.5){ alb = vec3(0.098); gloss = 0.22; sp = 36.0; }
  else if(m < 10.5) alb = vec3(0.98);
  else if(m < 11.5) alb = vec3(0.97, 0.78, 0.26);
  else if(m < 12.5) alb = vec3(1.0, 0.57, 0.675);
  else if(m < 13.5){ alb = vec3(0.80, 0.81, 0.84); gloss = 0.4; sp = 30.0; }
  else alb = vec3(0.93, 0.79, 0.60);

  vec3 L = normalize(vec3(-0.45, 0.78, 0.55));
  float dif = smoothstep(-0.45, 0.85, dot(nor, L));
  float sh = softShadow(p + nor * 0.012, L);
  float ao = calcAO(p, nor);
  float lit = dif * mix(0.5, 1.0, sh) * mix(0.45, 1.0, ao);
  vec3 dark = pow(alb, vec3(1.75)) * 0.72 + alb * 0.08;
  vec3 col = mix(dark, alb, lit);
  col += alb * 0.07 * max(0.0, dot(nor, normalize(vec3(0.6, -0.4, 0.5))));
  col += gloss * pow(max(dot(nor, normalize(L - rd)), 0.0), sp) * sh;
  float fr = pow(1.0 - max(dot(nor, -rd), 0.0), 3.0);
  col += fr * 0.20 * sqrt(alb);
  return col;
}

void main(){
  vec2 uv = (gl_FragCoord.xy * 2.0 - uRes) / uRes.y;
  uv = uv * uView.z + uView.xy;
  gPx = 1.35 * 1.07 * uView.z / uRes.y;

  Kit A = uKitA, B = uKitB;
  float k = uMorph;
  gEye = mix(A.eye, B.eye, k); gEyeTilt = mix(A.tilt, B.tilt, k); gHat = mix(A.hat, B.hat, k); gEyeShape = mix(A.shape, B.shape, k);
  gDome = mix(A.dome, B.dome, k); gSlab = mix(A.slab, B.slab, k); gBox = mix(A.box, B.box, k); gEar = mix(A.ear, B.ear, k); gHeadX = mix(A.headX, B.headX, k);
  vec2 flags = mix(A.flags, B.flags, k);
  gVisor = flags.x; gSquare = flags.y;
  gTaper = mix(A.taper, B.taper, k);
  int lead = k < 0.5 ? uCA : uCB;
  gGem = gemOf(lead);
  float earY = gEar.y - 0.03, earX = gHeadX;
  float ty = min(mix(-1.0, gEye.y, uFit[0]) + 0.06, gEye.y - 0.38);
  vec3 probeAt = vec3(0.0);
  if(uProbe == 1){
    int stage = int(gl_FragCoord.x);
    float m = stage == 0 ? mix(-1.0, gEye.y, uFit[0]) : stage == 5 ? mix(gEye.y, 1.3, uFit[5]) : 1.2 * uFit[stage];
    float y = stage == 1 ? ty : stage == 2 ? ty + 0.1 : earY;
    vec3 at = stage == 0 || stage == 5 ? vec3(gHeadX, m, 0.0)
      : stage < 3 ? vec3(gHeadX, y, m)
      : vec3(earX + (stage == 3 ? -m : m), earY, 0.0);
    probeAt = at;
  }
  gTie = vec2(ty, 1.2 * max(uFit[1], uFit[2]));
  vec2 sides = vec2(earX - 1.2 * uFit[3], earX + 1.2 * uFit[4]);
  gPhones = vec2(0.5 * (sides.x + sides.y), 0.5 * (sides.y - sides.x));
  float top = mix(gEye.y, 1.3, uFit[5]);
  gTop = vec2(gHeadX, top);
  if(uCA == 22) gTop = vec2(0.10, 0.69);

  vec3 ro = vec3(0.0, 0.8, 6.5);
  vec3 f = normalize(-ro);
  vec3 rt = normalize(cross(f, vec3(0.0, 1.0, 0.0)));
  vec3 up = cross(rt, f);
  vec3 rd = normalize(f * length(ro) + (uv.x * rt + uv.y * up) * 1.07);

  float t = 4.6; float md = 1e3; float mt = t; float m = -1.0; bool hit = false;
  if(uProbe == 1){ ro = probeAt - vec3(0.0, 0.10, 0.0); rd = vec3(0.0, 0.0, 1.0); t = 0.0; }
  for(int i = 0; i < 96 + uLoop; i++){
    vec2 h = map(ro + rd * t);
    if(uProbe == 1){ outColor = vec4(h.x < 0.0 ? 1.0 : 0.0, 0.0, 0.0, 1.0); return; }
    if(h.x < md){ md = h.x; mt = t; m = h.y; }
    if(h.x < 0.0002 * t){ hit = true; mt = t; m = h.y; break; }
    t += h.x;
    if(t > 9.0) break;
  }

  vec3 col = vec3(0.0); float alpha = 0.0;
  float edge = gPx * 0.75;
  if(hit) alpha = 1.0;
  else if(md < edge) alpha = 1.0 - md / edge;
  if(alpha > 0.0){
    col = shade(ro + rd * mt, rd, m);
    if(uGhost > 0.0 && m < 5.75) alpha *= 1.0 - uGhost;
  }

  float ground = 0.0;
  if(uGround > 0.0 && rd.y < 0.0){
    vec3 g = ro + rd * ((-0.735 - ro.y) / rd.y);
    ground = uGround * 0.2 * smoothstep(1.25, 0.25, length(vec2(g.x / 0.56, g.z / 0.44)));
  }
  col = clamp(col, 0.0, 1.0);
  outColor = vec4(col * alpha, alpha + ground * (1.0 - alpha));
}`;

let gl = null;
let glCanvas = null;
let glProgram = null;
let glShaders = [];
let uni = {};
let state = 'untried';
let initTimer = 0;
let pollTimer = 0;
const MAX = 720;
const COMPILE_TIMEOUT = 10_000;
const active = new Set();
const availabilityListeners = new Set();

const isAvailable = () => state === 'ok' && Boolean(gl) && !gl.isContextLost();

function setState(next) {
  if (state === next) return;
  state = next;
  for (const listener of availabilityListeners) listener();
}

const FAILED_KEY = `nod.clay.failed.${FRAG.length}`;
const FAILED_FOR = 7 * 86_400_000;
let drawn = false;
let settling = false;

function failedRecently() {
  try {
    return Date.now() - Number(window.localStorage.getItem(FAILED_KEY)) < FAILED_FOR;
  } catch {
    return false;
  }
}

function releaseGl() {
  if (glCanvas) glCanvas.removeEventListener('webglcontextlost', onContextLost);
  if (gl) {
    try {
      if (!gl.isContextLost()) {
        for (const shader of glShaders) gl.deleteShader(shader);
        if (glProgram) gl.deleteProgram(glProgram);
        gl.getExtension('WEBGL_lose_context')?.loseContext();
      }
    } catch {}
  }
  glShaders = [];
  glProgram = null;
  uni = {};
  gl = null;
  glCanvas = null;
}

function onContextLost() {
  fail(true);
}

function fail(persist = true) {
  if (initTimer) {
    window.clearTimeout(initTimer);
    initTimer = 0;
  }
  if (pollTimer) {
    window.clearTimeout(pollTimer);
    pollTimer = 0;
  }
  releaseGl();
  if (persist && !drawn) {
    try {
      window.localStorage.setItem(FAILED_KEY, String(Date.now()));
    } catch {}
  }
  setState('failed');
}

const KIT_BASE = {
  eye: [0.225, 0.13, 0.531],
  tilt: 0.38,
  hat: [0.72, 1],
  shape: [1, 0, 1],
  dome: [-0.1, 0.1, 0.62, 0.92],
  slab: [0, 0.545],
  box: [0.4, 0.33, 0.2],
  ear: [0.615, 0.1],
  headX: 0,
  flags: [0, 0],
  taper: 0,
};
const KITS = {
  6: { eye: [0.21, 0.07, 0.548], tilt: 0, slab: [1, 0.545], flags: [1, 0] },
  11: {
    eye: [0.21, 0.11, 0.125],
    tilt: 0,
    hat: [0.68, 1],
    slab: [1, 0.125],
    box: [0.55, 0.07, 0.05],
    ear: [0.6, 0.05],
  },
  12: { eye: [0.16, 0.165, 0.412], tilt: 0.3, dome: [-0.08, 0.26, 0.54, 0.85], flags: [1, 0] },
  13: { eye: [0.14, 0.394, 0.225], tilt: 0, slab: [1, 0.222], flags: [1, 0] },
  14: { eye: [0.246, 0.117, 0.328], tilt: 0, slab: [1, 0.323], flags: [0, 1] },
  15: {
    eye: [0.17, 0.06, 0.235],
    tilt: 0,
    hat: [0.66, 0.6],
    slab: [1, 0.23],
    box: [0.26, 0.1, 0.13],
    ear: [0.5, 0.17],
  },
  17: {
    eye: [0.26, 0.37, 0.4],
    tilt: 0.5,
    shape: [1.28, 0, 1.2],
    dome: [-0.3, 0.22, 0.57, 0.95],
    ear: [0.5, 0.22],
  },
  19: {
    eye: [0.17, 0.06, 0.336],
    tilt: 0.46,
    hat: [0.83, 0.6],
    dome: [-0.4, 0.2, 0.375, 1],
    ear: [0.34, 0.06],
  },
  77: {
    eye: [0.2, -0.07, 0.35],
    tilt: 0.07,
    hat: [0.46, 0.68],
    slab: [1, 0.35],
    box: [0.5, 0.14, 0.22],
    ear: [0.73, -0.09],
    headX: 0.04,
  },
  60: {
    eye: [0.225, 0.07, 0.531],
    hat: [0.64, 1],
    dome: [-0.3, 0.02, 0.62, 0.92],
    ear: [0.615, 0.02],
  },
  22: {
    eye: [0.15, 0.07, 0.2],
    tilt: 0,
    hat: [0.81, 0.5],
    shape: [1, 0, 0.9],
    slab: [1, 0.2],
    box: [0.35, 0.11, 0.09],
    ear: [0.44, 0.07],
    headX: 0.02,
  },
  26: {
    eye: [0.2, 0.06, 0.5],
    hat: [0.76, 0.44],
    dome: [-0.06, -0.06, 0.55, 1],
    ear: [0.55, 0.12],
  },
  28: {
    eye: [0.2, -0.02, 0.56],
    tilt: 0,
    hat: [0.664, 0.8],
    slab: [1, 0.56],
    box: [0.39, 0.39, 0.17],
    ear: [0.585, 0.06],
  },
  29: {
    eye: [0.215, 0.06, 0.554],
    tilt: 0.37,
    hat: [0.58, 0.97],
    dome: [-0.02, -0.02, 0.6, 1],
    ear: [0.595, 0],
  },
  32: { eye: [0.19, -0.04, 0.38], tilt: 0, slab: [1, 0.38], flags: [1, 0] },
  33: { eye: [0.2, 0.04, 0.519], tilt: 0.37, dome: [-0.02, -0.02, 0.56, 1], flags: [1, 0] },
  35: { eye: [0.15, 0.17, 0.36], tilt: 0, slab: [1, 0.36], flags: [1, 0] },
  38: { eye: [0.18, 0.18, 0.105], tilt: 0, slab: [1, 0.1], flags: [1, 0] },
  40: { eye: [0.16, 0.35, 0.225], tilt: 0, slab: [1, 0.22], flags: [1, 0] },
  41: { eye: [0.12, 0.24, 0.155], tilt: 0, shape: [1, 0, 0.9], slab: [1, 0.15], flags: [1, 0] },
  44: {
    eye: [0.18, 0.16, 0.466],
    tilt: 0.37,
    dome: [0.14, 0.14, 0.5, 1],
    flags: [1, 0],
    taper: -0.3,
  },
  45: { eye: [0.16, 0.24, 0.315], tilt: 0, slab: [1, 0.31], flags: [1, 0], taper: -0.12 },
  47: { shape: [1, 0, 1.25] },
  48: {
    eye: [0.18, 0, 0.225],
    tilt: 0,
    hat: [0.6, 0.62],
    slab: [1, 0.22],
    box: [0.48, 0.13, 0.09],
    ear: [0.6, 0.22],
  },
  49: {
    eye: [0.19, 0, 0.225],
    tilt: 0,
    hat: [0.66, 0.6],
    slab: [1, 0.22],
    box: [0.48, 0.13, 0.09],
    ear: [0.66, -0.03],
  },
  62: {
    eye: [0.16, 0.06, 0.27],
    tilt: 0,
    hat: [0.62, 0.55],
    slab: [1, 0.25],
    box: [0.4, 0.13, 0.09],
    ear: [0.58, 0.04],
  },
  74: {
    eye: [0.18, 0.06, 0.35],
    tilt: 0.25,
    hat: [0.4, 0.55],
    slab: [1, 0.35],
    box: [0.26, 0.02, 0.33],
    ear: [0.7, 0.02],
  },
  50: {
    eye: [0.18, 0.2, 0.225],
    tilt: 0,
    hat: [0.636, 0.8],
    slab: [1, 0.22],
    box: [0.43, 0.13, 0.09],
    ear: [0.52, 0.2],
    taper: -0.3,
  },
  53: {
    eye: [0.13, 0.31, 0.313],
    tilt: 0.39,
    shape: [1, 0, 0.9],
    dome: [-0.3, 0.28, 0.34, 1],
    ear: [0.36, 0.28],
    taper: 0.33,
  },
  63: {
    eye: [0.19, -0.02, 0.606],
    tilt: 0.28,
    shape: [1, 0, 0.9],
    dome: [-0.02, -0.02, 0.7, 0.9],
    flags: [1, 0],
  },
  64: { eye: [0.246, 0.251, 0.328], tilt: 0, slab: [1, 0.323], flags: [0, 1] },
  65: { eye: [0.246, 0.117, 0.328], tilt: 0, slab: [1, 0.323], flags: [0, 1] },
  66: { eye: [0.246, 0.117, 0.205], tilt: 0, slab: [1, 0.2], flags: [0, 1] },
  67: { eye: [0.246, 0.117, 0.328], tilt: 0, slab: [1, 0.323], flags: [0, 1] },
  68: { eye: [0.123, 0.117, 0.205], tilt: 0, slab: [1, 0.2], flags: [0, 1] },
  69: { eye: [0.123, 0.251, 0.205], tilt: 0, slab: [1, 0.2], flags: [0, 1] },
  70: { eye: [0.246, 0.117, 0.205], tilt: 0, slab: [1, 0.2], flags: [0, 1] },
  71: { eye: [0.246, 0.117, 0.205], tilt: 0, slab: [1, 0.2], flags: [0, 1] },
  54: { eye: [0.2, -0.17, 0.125], tilt: 0, slab: [1, 0.125], flags: [1, 0] },
  55: {
    eye: [0.243, 0.073, 0.461],
    tilt: 0.45,
    shape: [1, 0, 0.9],
    dome: [-0.152, 0.028, 0.558, 0.92],
    ear: [0.56, 0.03],
  },
  56: { eye: [0.21, 0.06, 0.446], tilt: 0.42, dome: [0.16, 0.16, 0.52, 0.96], ear: [0.52, 0.14] },
  24: {
    eye: [0.15, 0.08, 0.32],
    tilt: 0,
    hat: [0.79, 0.6],
    shape: [1, 0, 0.95],
    slab: [1, 0.32],
    box: [0.36, 0.1, 0.22],
    ear: [0.5, 0.12],
    headX: -0.04,
  },
  59: {
    eye: [0.15, 0.08, 0.32],
    tilt: 0,
    hat: [0.79, 0.6],
    shape: [1, 0, 0.95],
    slab: [1, 0.32],
    box: [0.36, 0.1, 0.22],
    ear: [0.5, 0.12],
    headX: -0.05,
  },
};

function setKit(name, c) {
  const kit = { ...KIT_BASE, ...KITS[c] };
  for (const [field, value] of Object.entries(kit)) {
    const at = uni[`${name}.${field}`];
    if (!at) continue;
    if (typeof value === 'number') gl.uniform1f(at, value);
    else gl[`uniform${value.length}fv`](at, value);
  }
}

function finishProgram(prog, vs, fs) {
  try {
    if (state !== 'loading' || !gl || gl.isContextLost()) {
      fail();
      return;
    }
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
      const err =
        (!gl.getShaderParameter(vs, gl.COMPILE_STATUS) && gl.getShaderInfoLog(vs)) ||
        (!gl.getShaderParameter(fs, gl.COMPILE_STATUS) && gl.getShaderInfoLog(fs)) ||
        gl.getProgramInfoLog(prog);
      throw new Error(err || 'WebGL program link failed');
    }
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    glShaders = [];
    uni = {};
    gl.useProgram(prog);
    gl.bindVertexArray(gl.createVertexArray());
    const count = gl.getProgramParameter(prog, gl.ACTIVE_UNIFORMS);
    for (let i = 0; i < count; i++) {
      const { name } = gl.getActiveUniform(prog, i);
      uni[name] = gl.getUniformLocation(prog, name);
    }
    gl.disable(gl.BLEND);
    setState('ok');
  } catch (err) {
    console.error('Clay renderer unavailable:', err);
    fail();
  }
}

function softwareRenderer(context) {
  const info = context.getExtension('WEBGL_debug_renderer_info');
  const renderer = info ? String(context.getParameter(info.UNMASKED_RENDERER_WEBGL)) : '';
  return /swiftshader|llvmpipe|softpipe|basic render|software/i.test(renderer);
}

function startInit() {
  if (state !== 'loading') return;
  try {
    glCanvas = document.createElement('canvas');
    glCanvas.width = glCanvas.height = MAX;
    gl = glCanvas.getContext('webgl2', {
      alpha: true,
      premultipliedAlpha: true,
      antialias: false,
      failIfMajorPerformanceCaveat: true,
    });
    if (!gl || softwareRenderer(gl)) {
      fail();
      return;
    }
    glCanvas.addEventListener('webglcontextlost', onContextLost);
    const parallel = gl.getExtension('KHR_parallel_shader_compile');
    const vs = gl.createShader(gl.VERTEX_SHADER);
    gl.shaderSource(vs, VERT);
    gl.compileShader(vs);
    const fs = gl.createShader(gl.FRAGMENT_SHADER);
    gl.shaderSource(fs, FRAG);
    gl.compileShader(fs);
    const prog = gl.createProgram();
    glShaders = [vs, fs];
    glProgram = prog;
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fs);
    gl.linkProgram(prog);
    if (!parallel) {
      finishProgram(prog, vs, fs);
      return;
    }
    const started = performance.now();
    const poll = () => {
      pollTimer = 0;
      if (state !== 'loading' || !gl || gl.isContextLost()) {
        fail();
        return;
      }
      if (gl.getProgramParameter(prog, parallel.COMPLETION_STATUS_KHR)) {
        finishProgram(prog, vs, fs);
        return;
      }
      if (performance.now() - started > COMPILE_TIMEOUT) {
        console.error('Clay renderer timed out compiling shaders');
        fail(false);
        return;
      }
      pollTimer = window.setTimeout(poll, 50);
    };
    pollTimer = window.setTimeout(poll, 50);
  } catch (err) {
    console.error('Clay renderer unavailable:', err);
    fail();
  }
}

function scheduleInit() {
  if (state !== 'untried') return;
  if (failedRecently()) {
    state = 'failed';
    return;
  }
  state = 'loading';
  initTimer = window.setTimeout(() => {
    initTimer = 0;
    startInit();
  }, 50);
}

export const clayAvailable = () => isAvailable();

export function subscribeClayAvailability(listener) {
  availabilityListeners.add(listener);
  scheduleInit();
  return () => {
    availabilityListeners.delete(listener);
  };
}

const REST = restPose();
const FRAME = [0, -0.09, 1.03];
const FRAME_GROUND = [0, -0.12, 1.06];
const GHOST = { base: '#b4b4b4', shade: '#9a9a9a', light: PAPER, line: INK, onLine: PAPER };

const frameOf = (opts) => (opts.ground ? FRAME_GROUND : FRAME);
const viewOf = (opts) => {
  const [x, y, zoom] = frameOf(opts);
  return [x, y, zoom * (opts.bleed || 1)];
};

const FITS = {
  0: [0.34131, 0.29956, 0.38989, 0.5166, 0.5166, 0.50415],
  2: [0.34131, 0.29956, 0.38989, 0.5166, 0.5166, 0.50415],
  4: [0.34131, 0.29956, 0.38989, 0.5166, 0.5166, 0.50415],
  6: [0.37402, 0.39404, 0.43823, 0.49976, 0.49976, 0.46338],
  11: [0.34253, 0.09985, 0.09985, 0.49976, 0.49976, 0.47876],
  12: [0.34155, 0.23755, 0.3208, 0.44653, 0.44653, 0.50659],
  13: [0.27271, 0.13574, 0.17993, 0.36646, 0.36646, 0.40381],
  14: [0.44678, 0.06372, 0.16602, 0.47363, 0.47363, 0.18237],
  15: [0.46484, 0.17236, 0.19165, 0.58154, 0.58154, 0.52417],
  17: [0.28125, 0.32861, 0.42139, 0.41577, 0.41577, 0.37622],
  19: [0.35864, 0.31421, 0.34619, 0.31738, 0.31738, 0.58862],
  22: [0.44141, 0.15332, 0.1665, 0.47046, 0.40161, 0.51611],
  24: [0.35205, 0.18433, 0.23853, 0.40771, 0.41479, 0.50806],
  26: [0.38721, 0.23804, 0.33936, 0.44092, 0.44092, 0.5564],
  28: [0.38794, 0.43311, 0.46631, 0.46655, 0.46655, 0.3938],
  29: [0.35864, 0.21802, 0.33984, 0.49976, 0.49976, 0.41919],
  32: [0.47925, 0.30322, 0.31665, 0.48315, 0.48315, 0.25366],
  33: [0.40405, 0.21045, 0.32666, 0.46045, 0.46045, 0.39673],
  35: [0.35913, 0.2998, 0.2998, 0.35815, 0.35815, 0.32739],
  38: [0.6272, 0.08325, 0.08325, 0.45825, 0.45825, 0.29443],
  40: [0.37061, 0.18115, 0.18311, 0, 0, 0.26294],
  41: [0.30664, 0.12476, 0.12476, 0.34985, 0.34985, 0.30176],
  44: [0.33203, 0.05591, 0.12622, 0.41235, 0.41235, 0.4209],
  45: [0.58887, 0.2085, 0.229, 0.30981, 0.30981, 0.27344],
  47: [0.34131, 0.29956, 0.38989, 0.5166, 0.5166, 0.50415],
  48: [0.47681, 0.16968, 0.18311, 0.49365, 0.49365, 0.36401],
  49: [0.38013, 0.17896, 0.18311, 0.54565, 0.54565, 0.43066],
  50: [0.31909, 0.16992, 0.18311, 0.43652, 0.43652, 0.26221],
  53: [0.29077, 0.29468, 0.36572, 0.30737, 0.30737, 0.31299],
  54: [0.45801, 0.09985, 0.09985, 0.49976, 0.49976, 0.57813],
  55: [0.35889, 0.27832, 0.53809, 0.46729, 0.46729, 0.41797],
  56: [0.62207, 0.3103, 0.31079, 0.43115, 0.43115, 0.48364],
  58: [0.34131, 0.29956, 0.38989, 0.65503, 0.65503, 0.64087],
  59: [0.35205, 0.2666, 0.2666, 0.38892, 0.4231, 0.51343],
  60: [0.45801, 0.4751, 0.4751, 0.5166, 0.5166, 0.46338],
  62: [0.34912, 0.15405, 0.16821, 0.48926, 0.48926, 0.52417],
  63: [0.72461, 0, 0, 0.57397, 0.57397, 0.20435],
  64: [0.29199, 0.06372, 0.16602, 0.57617, 0.57617, 0.20581],
  65: [0.44678, 0.06372, 0.16602, 0.47363, 0.47363, 0.40894],
  66: [0.3269, 0.26855, 0.26855, 0.47363, 0.47363, 0.18237],
  67: [0.3269, 0.26855, 0.26855, 0.47363, 0.47363, 0.29565],
  68: [0.3269, 0.16602, 0.16602, 0.26855, 0.26855, 0.52222],
  69: [0.29199, 0.16602, 0.16602, 0.57617, 0.57617, 0.46118],
  70: [0.3269, 0.26855, 0.26855, 0.37109, 0.37109, 0.52222],
  71: [0.68677, 0, 0.06372, 0.47363, 0.47363, 0.52222],
  74: [0.47192, 0.14795, 0.22632, 0.58081, 0.58081, 0.25806],
  77: [0.42798, 0.2605, 0.28149, 0.60205, 0.60645, 0.37207],
};
const fitOf = (c) => FITS[c] ?? FITS[0];

function draw(ctx, px, look, pose, opts) {
  if (state !== 'ok' || !gl || gl.isContextLost()) {
    if (state === 'ok') fail();
    return;
  }
  const p = pose || REST;
  const fit = fitOf(look.a);
  if (!fit || gl.isContextLost()) {
    fail();
    return;
  }
  gl.viewport(0, 0, px, px);
  gl.uniform1fv(uni['uFit[0]'], fit);
  gl.clearColor(0, 0, 0, 0);
  gl.clear(gl.COLOR_BUFFER_BIT);

  const c = opts.ghost ? GHOST : roles(look.color);
  gl.uniform2f(uni.uRes, px, px);
  gl.uniform3fv(uni.uView, viewOf(opts));
  gl.uniform1i(uni.uCA, look.a);
  gl.uniform1i(uni.uCB, look.b);
  gl.uniform1f(uni.uMorph, look.morph);
  setKit('uKitA', look.a);
  setKit('uKitB', look.b);
  gl.uniform1i(uni.uHead, HEAD[look.head] || 0);
  gl.uniform1i(uni.uFace, FACE[look.face] || 0);
  gl.uniform1i(uni.uBody, BODY[look.body] || 0);
  gl.uniform3fv(uni.uBase, rgb(c.base));
  gl.uniform3fv(uni.uShade, rgb(c.shade));
  gl.uniform3fv(uni.uLine, rgb(c.line));
  gl.uniform3fv(uni.uLight, rgb(c.light));
  gl.uniform3fv(uni.uOnLine, rgb(c.onLine));

  const pitch = p.nod * 0.4 + p.eyeY * 0.16;
  const yaw = p.eyeX * 0.32;
  const roll = (-p.tilt * Math.PI) / 180;
  const cx = Math.cos(pitch),
    sx = Math.sin(pitch);
  const cy = Math.cos(yaw),
    sy = Math.sin(yaw);
  const cz = Math.cos(roll),
    sz = Math.sin(roll);
  gl.uniformMatrix3fv(uni.uRot, false, [
    cz * cy - sz * sx * sy,
    -sz * cx,
    cz * sy + sz * sx * cy,
    sz * cy + cz * sx * sy,
    cz * cx,
    sz * sy - cz * sx * cy,
    -cx * sy,
    sx,
    cx * cy,
  ]);
  const unit = 1.07 / 60;
  const sq = p.squash;
  gl.uniform2f(uni.uOffset, p.shake * unit, p.bob * unit - p.nod * 0.02);
  gl.uniform2f(
    uni.uScale,
    (1 - 0.007 * p.breath) * (1 + 0.08 * sq),
    (1 + 0.014 * p.breath) * (1 - 0.1 * sq),
  );
  gl.uniform4f(uni.uEye, p.eyeX, -p.eyeY, p.openL, p.openR);
  gl.uniform1f(uni.uMood, p.mood);
  const RAD = Math.PI / 180;
  gl.uniform2f(uni.uSway, p.swing * RAD, Math.max(-0.3, Math.min(0.3, 1.1 * p.lift * RAD)));
  gl.uniform1f(uni.uEyeScale, p.eyeScale);
  gl.uniform1f(uni.uGround, opts.ground ? Math.max(0.35, 1 - p.bob / 14) : 0);
  gl.uniform1f(uni.uGhost, opts.ghost ? 0.8 : 0);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
  if (gl.isContextLost()) {
    fail();
    return;
  }
  if (!drawn && !settling) {
    settling = true;
    window.setTimeout(() => {
      drawn = state === 'ok' && !gl.isContextLost();
      settling = false;
    }, 1000);
  }

  ctx.clearRect(0, 0, px, px);
  ctx.drawImage(glCanvas, 0, MAX - px, px, px, 0, 0, px, px);
}

function sameFrame(prev, px, look, morph, pose) {
  if (!prev) return false;
  if (
    prev.px !== px ||
    prev.a !== look.a ||
    prev.b !== look.b ||
    prev.color !== look.color ||
    prev.head !== look.head ||
    prev.face !== look.face ||
    prev.body !== look.body
  ) {
    return false;
  }
  return (
    Math.abs(prev.morph - morph) < 0.003 &&
    Math.abs(prev.tilt - pose.tilt) < 0.05 &&
    Math.abs(prev.squash - pose.squash) < 0.004 &&
    Math.abs(prev.bob - pose.bob) < 0.04 &&
    Math.abs(prev.shake - pose.shake) < 0.04 &&
    Math.abs(prev.nod - pose.nod) < 0.004 &&
    Math.abs(prev.eyeX - pose.eyeX) < 0.005 &&
    Math.abs(prev.eyeY - pose.eyeY) < 0.005 &&
    Math.abs(prev.openL - pose.openL) < 0.006 &&
    Math.abs(prev.openR - pose.openR) < 0.006 &&
    Math.abs(prev.mood - pose.mood) < 0.006 &&
    Math.abs(prev.eyeScale - pose.eyeScale) < 0.005 &&
    Math.abs(prev.breath - pose.breath) < 0.06 &&
    Math.abs(prev.swing - pose.swing) < 0.08 &&
    Math.abs(prev.lift - pose.lift) < 0.08
  );
}

export function createClay(host, cfg, opts = {}) {
  const canvas = document.createElement('canvas');
  canvas.className = 'avatar-canvas';
  canvas.setAttribute('aria-hidden', 'true');
  host.append(canvas);
  const ctx = canvas.getContext('2d');
  const first = CHAR[cfg.character] ?? 0;
  const look = {
    a: first,
    b: first,
    morph: 0,
    color: cfg.color,
    head: cfg.head,
    face: cfg.face,
    body: cfg.body,
  };
  let px = 0;
  let lastDrawn = null;

  function resize(width) {
    const css = width || host.clientWidth || 48;
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const next = Math.min(MAX, Math.max(16, Math.round(css * dpr)));
    if (next !== px) {
      px = next;
      canvas.width = canvas.height = px;
      lastDrawn = null;
      return true;
    }
    return false;
  }
  resize();

  let lastPose = null;
  const watch =
    'ResizeObserver' in window
      ? new ResizeObserver((entries) => {
          const width = entries[0]?.contentRect?.width;
          if (resize(width) && lastPose) api.render(lastPose, 0);
        })
      : null;
  watch?.observe(host);

  const api = {
    update(next, instant = false) {
      const target = CHAR[next.character] ?? 0;
      if (target !== look.b || instant) {
        if (opts.animated === false || instant) {
          look.a = look.b = target;
          look.morph = 0;
        } else {
          look.a = look.morph > 0.5 ? look.b : look.a;
          look.b = target;
          look.morph = 0;
        }
      }
      look.color = next.color;
      look.head = next.head;
      look.face = next.face;
      look.body = next.body;
      cfg = next;
      lastDrawn = null;
    },
    render(pose, dt = 0) {
      if (look.a !== look.b) {
        look.morph = Math.min(1, look.morph + dt / MORPH);
        if (look.morph >= 1) {
          look.a = look.b;
          look.morph = 0;
        }
      }
      const eased = look.morph * look.morph * (3 - 2 * look.morph);
      const p = pose || REST;
      lastPose = p;
      if (!px) resize();
      if (sameFrame(lastDrawn, px, look, eased, p)) return;
      draw(ctx, px, { ...look, morph: eased }, p, opts);
      lastDrawn = {
        px,
        a: look.a,
        b: look.b,
        morph: eased,
        color: look.color,
        head: look.head,
        face: look.face,
        body: look.body,
        tilt: p.tilt,
        squash: p.squash,
        bob: p.bob,
        shake: p.shake,
        nod: p.nod,
        eyeX: p.eyeX,
        eyeY: p.eyeY,
        openL: p.openL,
        openR: p.openR,
        mood: p.mood,
        eyeScale: p.eyeScale,
        breath: p.breath,
        swing: p.swing,
        lift: p.lift,
      };
    },
    destroy() {
      active.delete(redraw);
      watch?.disconnect();
      canvas.remove();
    },
  };
  const redraw = () => {
    lastDrawn = null;
    api.render(lastPose || REST, 0);
  };
  active.add(redraw);
  return api;
}
