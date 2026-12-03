#include <cstdio>
#include <cstring>
#include <cstdint>
#include <cmath>
#include <cstdlib>
#include <string>
#include <vector>
struct serializer {};
namespace D1 {
#define   int8   int8_t
#define  int16  int16_t
#define  int32  int32_t
#define  int64  int64_t
#define  uint8  uint8_t
#define uint16 uint16_t
#define uint32 uint32_t
#define uint64 uint64_t
#define DSP1_CPP
#include "dsp1/dsp1emu.hpp"
#include "dsp1/dsp1emu.cpp"
#undef   int8
#undef  int16
#undef  int32
#undef  int64
#undef  uint8
#undef uint16
#undef uint32
#undef uint64
}
namespace DSP4i {
  #define  bool8  uint8_t
  #define   int8   int8_t
  #define  int16  int16_t
  #define  int32  int32_t
  #define  int64  int64_t
  #define  uint8  uint8_t
  #define uint16 uint16_t
  #define uint32 uint32_t
  #define uint64 uint64_t
  #define DSP4_CPP
  inline uint16 READ_WORD(uint8 *addr) { return (addr[0]) + (addr[1] << 8); }
  inline uint32 READ_DWORD(uint8 *addr) { return (addr[0]) + (addr[1] << 8) + (addr[2] << 16) + (addr[3] << 24); }
  inline void WRITE_WORD(uint8 *addr, uint16 data) { addr[0] = data; addr[1] = data >> 8; }
  #include "dsp4/dsp4emu.h"
  #include "dsp4/dsp4emu.c"
  #undef  bool8
  #undef   int8
  #undef  int16
  #undef  int32
  #undef  int64
  #undef  uint8
  #undef uint16
  #undef uint32
  #undef uint64
}
typedef int8_t int8; typedef int16_t int16; typedef int32_t int32; typedef uint8_t uint8; typedef uint16_t uint16; typedef uint32_t uint32; typedef unsigned uint;
#include "st0010/st0010.hpp"
#define ST0010_CPP
#include "st0010/data.hpp"
#include "st0010/opcodes.cpp"
#include "dsp2/dsp2.hpp"
#define DSP2_CPP
#include "dsp2/opcodes.cpp"
// DSP2 read/write/power copied from dsp2.cpp
#define auto auto
#include "dsp2_glue.inc"

static uint32_t rng = 12345;
static uint32_t rnd() { rng = rng * 1103515245u + 12345u; return (rng >> 8) & 0xffff; }
static int16_t rs(int lo, int hi) { return (int16_t)(lo + (int)(rnd() % (unsigned)(hi - lo + 1))); }

std::string ops; bool first;
void op(const char* k, unsigned a, unsigned d) { char b[64]; snprintf(b, 64, "%s[\"%s\",%u,%u]", first?"":",", k, a, d); ops += b; first = false; }
void begin() { ops.clear(); first = true; }
std::vector<std::string> scen;
void end(const char* chip, const char* name) { scen.push_back(std::string("{\"chip\":\"") + chip + "\",\"name\":\"" + name + "\",\"ops\":[" + ops + "]}"); }

// ---------------- DSP1
D1::Dsp1* d1;
void d1w(uint8_t v) { d1->setDr(v); op("w", 0, v); }
void d1r() { uint8_t v = d1->getDr(); op("r", 0, v); }
void d1sr() { uint8_t v = d1->getSr(); op("r", 1, v); }
void d1cmd(int cmd, std::vector<int16_t> in, int outs) {
  d1w(cmd);
  for (auto x : in) { d1w(x & 0xff); d1w((x >> 8) & 0xff); }
  for (int i = 0; i < outs; i++) { d1r(); d1r(); }
  d1sr(); d1sr();
}
struct C { int cmd, reads, writes; };
// ---------------- DSP4
void d4w(uint8_t v) { DSP4i::dsp4_byte = v; DSP4i::DSP4SetByte(); op("w", 0, v); }
bool d4drain() { int n = 0; while (DSP4i::DSP4.out_count) { if (DSP4i::DSP4.out_count > 500) return false; DSP4i::DSP4GetByte(); op("r", 0, DSP4i::dsp4_byte); if (++n > 600) return false; } return true; }
bool d4words(std::vector<int> ws) { for (int w : ws) { d4w(w & 0xff); if(!d4drain()) return false; d4w((w >> 8) & 0xff); if(!d4drain()) return false; } return true; }
// ---------------- DSP2
DSP2 dsp2;
void d2w(uint8_t v) { dsp2.write(0, v); op("w", 0, v); }
void d2drain() { while (dsp2.status.out_count) { op("r", 0, dsp2.read(0, 0)); } op("r", 1, dsp2.read(1, 0)); }
// ---------------- ST0010
ST0010 st;
void stw(unsigned a, uint8_t v) { st.write(a, v); op("w", a, v); }
void stram() { std::string h; char b[3]; for (int i = 0; i < 0x1000; i++) { snprintf(b, 3, "%02x", st.ram[i]); h += b; } ops += std::string(first?"":",") + "[\"ram\",\"" + h + "\"]"; first = false; }

int main() {
  // DSP1
  C cmds[] = {{0x00,2,1},{0x20,2,1},{0x10,2,2},{0x30,2,2},{0x04,2,2},{0x24,2,2},{0x08,3,2},{0x18,4,1},{0x38,4,1},{0x28,3,1},{0x0c,3,2},{0x2c,3,2},{0x1c,6,3},{0x3c,6,3},
    {0x01,4,0},{0x11,4,0},{0x21,4,0},{0x05,4,0},{0x0d,3,3},{0x1d,3,3},{0x2d,3,3},{0x09,3,3},{0x03,3,3},{0x13,3,3},{0x23,3,3},{0x0b,3,1},{0x1b,3,1},{0x2b,3,1},
    {0x14,6,3},{0x34,6,3},{0x0f,1,1},{0x2f,1,1},{0x07,1,1}};
  for (int seed = 0; seed < 6; seed++) {
    D1::Dsp1 dd; d1 = &dd; begin();
    for (auto& c : cmds) {
      for (int rep = 0; rep < 4; rep++) {
        std::vector<int16_t> in;
        for (int i = 0; i < c.reads; i++) in.push_back(seed < 3 ? rs(-32768, 32767) : rs(-4000, 4000));
        d1cmd(c.cmd, in, c.writes);
      }
    }
    // projection setup + raster/target/project
    for (int rep = 0; rep < 6; rep++) {
      std::vector<int16_t> p = { rs(-2000,2000), rs(-2000,2000), rs(50,1000), rs(100,2000), rs(50,500), rs(-32768,32767), rs(seed&1 ? -0x3fff : -0x7fff, seed&1 ? 0x3fff : 0x7fff) };
      d1cmd(0x02, p, 4);
      d1cmd(0x06, {rs(-2000,2000), rs(-2000,2000), rs(-500,500)}, 3);
      d1cmd(0x0e, {rs(-128,127), rs(-112,111)}, 2);
      d1cmd(0x26, {rs(-32768,32767), rs(-32768,32767), rs(-32768,32767)}, 3);
      // raster, continuous: 3 lines then write 0x8000 at a line end
      d1w(0x0a); d1w(rs(-100,100) & 0xff); d1w(0xff);
      for (int l = 0; l < 3; l++) for (int i = 0; i < 4; i++) { d1r(); d1r(); }
      d1sr(); d1sr();
    }
    char nm[32]; snprintf(nm, 32, "dsp1_seed%d", seed); end("dsp1", nm);
  }
  // DSP2
  for (int seed = 0; seed < 3; seed++) {
    dsp2.power(); begin();
    d2w(0x01); for (int i = 0; i < 32; i++) d2w(rnd()); d2drain();
    d2w(0x03); d2w(rnd() & 0x0f);
    int len = 1 + rnd() % 40; d2w(0x05); d2w(len); for (int i = 0; i < len * 2; i++) d2w(rnd()); d2drain();
    len = 1 + rnd() % 40; d2w(0x06); d2w(len); for (int i = 0; i < len; i++) d2w(rnd()); d2drain();
    d2w(0x09); for (int i = 0; i < 4; i++) d2w(rnd()); d2drain();
    int inl = 2 + rnd() % 60, outl = 1 + rnd() % 60; d2w(0x0d); d2w(inl); d2w(outl); for (int i = 0; i < (inl + 1) / 2; i++) d2w(rnd()); d2drain();
    inl = 2 + rnd() % 20; outl = inl + rnd() % 30; d2w(0x0d); d2w(inl); d2w(outl); for (int i = 0; i < (inl + 1) / 2; i++) d2w(rnd()); d2drain();
    char nm[32]; snprintf(nm, 32, "dsp2_seed%d", seed); end("dsp2", nm);
  }
  // ST0010
  for (int seed = 0; seed < 4; seed++) {
    st.power(); begin();
    for (int opn = 1; opn <= 8; opn++) {
      for (int rep = 0; rep < 3; rep++) {
        if (opn == 2) { int n = 1 + rnd() % 30; stw(0x24, n); stw(0x25, 0); for (int i = 0; i < 2*n; i++) { stw(0x40 + i, rnd()); stw(0x80 + i, rnd()); } }
        else if (opn == 5) { for (int a = 0xc0; a < 0xe2; a++) stw(a, rnd()); stw(0xd6, rnd() & 0x3f); stw(0xd7, 0); }
        else for (int a = 0; a < 6; a++) stw(a, rnd());
        stw(0x20, opn); stw(0x21, 0x80);
        stram();
      }
    }
    char nm[32]; snprintf(nm, 32, "st0010_seed%d", seed); end("st0010", nm);
  }
  // DSP4
  for (int seed = 0; seed < 6; seed++) {
    DSP4i::InitDSP4(); begin(); bool ok = true;
    auto cmd = [&](int c) { return d4words({c}); };
    ok &= cmd(0x0000) && d4words({rs(-32768,32767), rs(-32768,32767)});
    ok &= cmd(0x0011) && d4words({rs(-32768,32767), rs(-32768,32767), rs(-32768,32767), rs(-32768,32767)});
    ok &= cmd(0x000a) && d4words({rs(-32768,32767), rs(-32768,32767), rs(-32768,32767)});
    ok &= cmd(0x0003) && cmd(0x0005);
    for (int i = 0; i < 6 && ok; i++) ok &= cmd(0x000b) && d4words({rs(-20,280), rs(-20,260), rs(-32768,32767)});
    ok &= cmd(0x0006);
    ok &= cmd(0x000e);
    auto sm = [&]() { return (int)rs(-30, 30); };
    // OP01 / OP0F
    for (int which : {0x0001, 0x000f, 0x000d}) {
      std::vector<int> p;
      if (which == 0x000f) p.push_back(0);
      int wy = rs(20,40)<<16, wx = rs(-40,40)<<16;
      p.push_back(wy & 0xffff); p.push_back(wy >> 16);
      p.push_back(rs(30,60)); p.push_back(rs(0,20)); p.push_back(sm()); p.push_back(rs(150,220));
      p.push_back(wx & 0xffff); p.push_back(wx >> 16);
      p.push_back(sm()); p.push_back(rs(0x1000,0x2000)); p.push_back(sm());
      int d1 = rs(-0x8000,0x8000) & ~0xffff, d2 = sm() << 12;
      p.push_back(rs(0,0xffff)); p.push_back(rs(-2,2)); p.push_back(rs(0,0xffff)); p.push_back(rs(-2,2));
      p.push_back(rs(0x1000,0x7fff)); p.push_back(0);
      if (which == 0x000d) p.push_back(sm()); else { p.push_back(rs(0,0xffff)); p.push_back(sm()); }
      p.push_back(sm()); p.push_back(sm()); p.push_back(sm());
      (void)d1; (void)d2;
      ok &= cmd(which) && d4words(p);
      for (int it = 0; it < 5 && ok; it++) {
        if (which == 0x000f) for (int l = 0; l < 4 && DSP4i::DSP4_vars.DSP4_Logic == 1; l++) ok &= d4words({rs(0,0x7fff), rs(0,0x7fff)});
        int r = rnd() % 4;
        if (it == 4) { ok &= d4words({-0x8000}); break; }
        if (r == 0 && which != 0x000d) ok &= d4words({0x8001, rs(0x1000,0x7fff), sm(), sm()});
        ok &= d4words({rs(0x1000,0x7fff)}) && d4words({sm(), sm(), sm()});
      }
      // flush any lighting waits
      while (ok && !DSP4i::DSP4.waiting4command && DSP4i::DSP4_vars.DSP4_Logic == 1) ok &= d4words({rs(0,0x7fff), rs(0,0x7fff)});
    }
    // OP07 / OP10
    for (int which : {0x0007, 0x0010}) {
      std::vector<int> p;
      if (which == 0x0010) p.push_back(0);
      int wy = rs(20,40)<<16, wx = rs(-40,40)<<16;
      p.push_back(wy & 0xffff); p.push_back(wy >> 16);
      p.push_back(rs(30,60)); p.push_back(rs(0,20)); p.push_back(sm()); p.push_back(rs(150,220));
      p.push_back(wx & 0xffff); p.push_back(wx >> 16);
      p.push_back(sm()); p.push_back(rs(0x1000,0x2000)); p.push_back(sm());
      p.push_back(rs(0x1000,0x7fff)); p.push_back(rs(10,50)); p.push_back(rs(-20,0)); p.push_back(sm()); p.push_back(sm()); p.push_back(sm());
      ok &= cmd(which) && d4words(p);
      for (int it = 0; it < 5 && ok; it++) {
        if (which == 0x0010) for (int l = 0; l < 4 && DSP4i::DSP4_vars.DSP4_Logic == 1; l++) ok &= d4words({rs(0,0x7fff), rs(0,0x7fff)});
        if (it == 4) { ok &= d4words({-0x8000}); break; }
        ok &= d4words({rs(0x1000,0x7fff)});
        if (which == 0x0007) ok &= d4words({rs(10,50), rs(-20,0), sm(), sm(), sm()});
        else ok &= d4words({rs(10,50), rs(-20,0), sm(), sm()});
      }
      while (ok && !DSP4i::DSP4.waiting4command && DSP4i::DSP4_vars.DSP4_Logic == 1) ok &= d4words({rs(0,0x7fff), rs(0,0x7fff)});
    }
    // OP08
    {
      std::vector<int> p;
      for (int i = 0; i < 4; i++) p.push_back(rs(150,255));
      for (int i = 0; i < 4; i++) p.push_back(rs(0,100));
      for (int i = 0; i < 8; i++) p.push_back(0xa6);
      for (int i = 0; i < 4; i++) p.push_back(rs(0,255));
      for (int i = 0; i < 4; i++) p.push_back(rs(0,0x7fff));
      for (int i = 0; i < 4; i++) p.push_back(rs(150,200));
      for (int i = 0; i < 4; i++) p.push_back(rs(20,60));
      for (int i = 0; i < 4; i++) p.push_back(rs(-32768,32767));
      p.push_back(rs(0x1000,0x7fff)); p.push_back(sm()); p.push_back(rs(100,120)); p.push_back(sm()); p.push_back(rs(100,120));
      for (int i = 0; i < 4; i++) p.push_back(sm());
      ok &= cmd(0x0008) && d4words(p);
      for (int it = 0; it < 5 && ok; it++) {
        if (it == 4) { ok &= d4words({-0x8000}); break; }
        std::vector<int> q = {rs(0x1000,0x7fff), sm(), rs(80,120), sm(), rs(80,120)};
        int e = rnd() % 5; for (int i = 0; i < 4; i++) q.push_back(e == 0 && i == 0 ? 0xc001 : sm());
        ok &= d4words({q[0]}) && d4words(std::vector<int>(q.begin()+1, q.end()));
      }
    }
    // OP09
    ok &= cmd(0x0003) && cmd(0x0005);
    {
      ok &= cmd(0x0009) && d4words({128, 100, 0, 0, 255, 0, 224});
      for (int sp = 0; sp < 6 && ok; sp++) {
        int raster = rs(0, 0x100);
        int kind = rnd() % 3;
        if (kind == 0) { ok &= d4words({raster, 0}); continue; }
        if (kind == 1) {
          ok &= d4words({raster, 0x9000}) && d4words({rs(0,0xffff), sm(), sm(), sm(), sm(), rs(0x1000,0x7fff), sm()}) && d4words({sm(), rs(0,0xffff)});
        } else {
          ok &= d4words({raster, rs(0x1000,0x7fff)}) && d4words({sm(), sm(), sm(), sm(), rs(0,0xffff)});
        }
        for (int t = 0; t < 5 && ok; t++) {
          int h = rnd() % 6;
          if (h == 0) ok &= d4words({0});
          else { static const int hd[] = {0x20,0x40,0x60,0xa0,0xc0,0xe0,0x2e}; ok &= d4words({(int)((hd[rnd()%7] << 8) | (rnd() & 0xff))}) && d4words({rs(-40,40), rs(-40,40)}); }
        }
        ok &= d4words({0}) && d4words({0}) ; // stop (may toggle first)
        if (!DSP4i::DSP4.waiting4command && DSP4i::DSP4_vars.DSP4_Logic == 5) ok &= d4words({0x1000});
      }
      if (DSP4i::DSP4_vars.DSP4_Logic == 1) ok &= d4words({0, -0x8000}); else ok &= d4words({-0x8000});
      ok &= cmd(0x0006);
    }
    if (!ok) { fprintf(stderr, "dsp4 seed %d overflowed; skipped\n", seed); continue; }
    char nm[32]; snprintf(nm, 32, "dsp4_seed%d", seed); end("dsp4", nm);
  }
  printf("[\n");
  for (size_t i = 0; i < scen.size(); i++) printf("%s%s\n", scen[i].c_str(), i + 1 < scen.size() ? "," : "");
  printf("]\n");
}
