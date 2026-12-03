// Reference harness: compiles the ORIGINAL bsnes filter sources (bsnes/filter/*) unmodified
// and prints an FNV-1a 64 hash of every filter output for a set of deterministic test frames.
// The Rust test `tests/reference.rs` regenerates the same frames and compares against
// `tests/fixtures/reference_hashes.txt`, which is the stdout of this program.
//
// Build & run (BSNES = path to the bsnes source tree containing bsnes/filter):
//   clang++ -std=c++17 -O2 -I crates/filters/tests/harness -I $BSNES/bsnes \
//       crates/filters/tests/harness/harness.cpp -o /tmp/filter_harness
//   /tmp/filter_harness > crates/filters/tests/fixtures/reference_hashes.txt
//   (optional) /tmp/filter_harness dump <dir>   # also writes raw .bin outputs for debugging
//
// The only non-original code here is (a) the minimal `emulator/emulator.hpp` shim (types only),
// (b) the frame generator / hashing, and (c) the 2xSaI-family wrappers: the original wrappers in
// 2xsai.cpp/super-2xsai.cpp/super-eagle.cpp read one row *before* their static `temp` array
// (undefined memory), so the harness reproduces their 5-line conversion loop into a temp buffer
// that has a zero-filled guard prefix and calls the untouched `_2xSaI32`/`Super2xSaI32`/
// `SuperEagle32` cores directly. The Rust port uses the same zero-guard convention.

#include <emulator/emulator.hpp>
#include "filter/filter.hpp"
#include <cstdio>
#include <cstring>
#include <vector>
#include <string>

#undef register
#define register
#include "filter/sai/sai.cpp"

uint32_t* colortable;
#include "filter/snes_ntsc/snes_ntsc.h"
#include "filter/snes_ntsc/snes_ntsc.c"

#include "filter/none.cpp"
#include "filter/scanlines-light.cpp"
#include "filter/scanlines-dark.cpp"
#include "filter/scanlines-black.cpp"
#include "filter/pixellate2x.cpp"
#include "filter/scale2x.cpp"
#include "filter/2xsai.cpp"
#include "filter/super-2xsai.cpp"
#include "filter/super-eagle.cpp"
#include "filter/lq2x.cpp"
#include "filter/hq2x.cpp"
#include "filter/ntsc-rf.cpp"
#include "filter/ntsc-composite.cpp"
#include "filter/ntsc-svideo.cpp"
#include "filter/ntsc-rgb.cpp"

// ---- 2xSaI family: temp buffer with zero guard prefix (see header comment) ----
static const unsigned SAI_GUARD = 1024;
using SaICore = void (*)(uint8_t*, uint32_t, uint8_t*, uint8_t*, uint32_t, int, int);
struct SaITemp { std::vector<uint32_t> buf = std::vector<uint32_t>(SAI_GUARD + 512 * 480, 0); };
static SaITemp saiTemp[3];
static void saiRender(int which, SaICore core, uint32_t* colortable, uint32_t* output, uint outpitch,
                      const uint16_t* input, uint pitch, uint width, uint height) {
  uint32_t* temp = saiTemp[which].buf.data() + SAI_GUARD;
  for(unsigned y = 0; y < height; y++) {
    const uint16_t *line_in = (const uint16_t*)(((const uint8_t*)input) + pitch * y);
    uint32_t *line_out = temp + y * width;
    for(unsigned x = 0; x < width; x++) line_out[x] = colortable[line_in[x]];
  }
  core((unsigned char*)temp, width * sizeof(uint32_t), 0, (unsigned char*)output, outpitch, width, height);
}
static void r2xSaI(uint32_t* p, uint32_t* o, uint op, const uint16_t* i, uint ip, uint w, uint h) { saiRender(0, _2xSaI32, p, o, op, i, ip, w, h); }
static void rSuper2xSaI(uint32_t* p, uint32_t* o, uint op, const uint16_t* i, uint ip, uint w, uint h) { saiRender(1, Super2xSaI32, p, o, op, i, ip, w, h); }
static void rSuperEagle(uint32_t* p, uint32_t* o, uint op, const uint16_t* i, uint ip, uint w, uint h) { saiRender(2, SuperEagle32, p, o, op, i, ip, w, h); }

struct FilterDef { const char* name; Filter::Size size; Filter::Render render; uint maxw, maxh; };
static FilterDef filters[] = {
  {"None",             &Filter::None::size,           &Filter::None::render,           0xffffffff, 0xffffffff},
  {"Scanlines (66%)",  &Filter::ScanlinesLight::size, &Filter::ScanlinesLight::render, 512, 240},
  {"Scanlines (33%)",  &Filter::ScanlinesDark::size,  &Filter::ScanlinesDark::render,  512, 240},
  {"Scanlines (0%)",   &Filter::ScanlinesBlack::size, &Filter::ScanlinesBlack::render, 512, 240},
  {"Pixellate2x",      &Filter::Pixellate2x::size,    &Filter::Pixellate2x::render,    512, 480},
  {"Scale2x",          &Filter::Scale2x::size,        &Filter::Scale2x::render,        256, 240},
  {"2xSaI",            &Filter::_2xSaI::size,         &r2xSaI,                         256, 240},
  {"Super 2xSaI",      &Filter::Super2xSaI::size,     &rSuper2xSaI,                    256, 240},
  {"Super Eagle",      &Filter::SuperEagle::size,     &rSuperEagle,                    256, 240},
  {"LQ2x",             &Filter::LQ2x::size,           &Filter::LQ2x::render,           256, 240},
  {"HQ2x",             &Filter::HQ2x::size,           &Filter::HQ2x::render,           256, 240},
  {"NTSC (RF)",        &Filter::NTSC_RF::size,        &Filter::NTSC_RF::render,        512, 480},
  {"NTSC (Composite)", &Filter::NTSC_Composite::size, &Filter::NTSC_Composite::render, 512, 480},
  {"NTSC (S-Video)",   &Filter::NTSC_SVideo::size,    &Filter::NTSC_SVideo::render,    512, 480},
  {"NTSC (RGB)",       &Filter::NTSC_RGB::size,       &Filter::NTSC_RGB::render,       512, 480},
};

// ---- deterministic test data (mirrored exactly in tests/common/mod.rs) ----
static uint32_t rngState;
static uint32_t rng() { uint32_t x = rngState; x ^= x << 13; x ^= x >> 17; x ^= x << 5; return rngState = x; }

static const uint IN_PITCH = 520;  // u16 units; > width so out-of-width garbage is present
struct Frame { uint w, h; bool gradient; uint32_t seed; };
static Frame frames[] = {
  {256, 239, false, 1}, {256, 224, false, 2}, {256, 224, true, 0},
  {512, 224, false, 3}, {256, 448, false, 4}, {512, 448, false, 5}, {512, 448, true, 0},
};

static std::vector<uint16_t> makeFrame(const Frame& f) {
  std::vector<uint16_t> v(IN_PITCH * f.h);
  rngState = f.seed ? f.seed * 0x9E3779B9u : 0x12345678u;
  uint16_t pal[8];
  for(auto& p : pal) p = rng() & 0x7fff;
  for(uint y = 0; y < f.h; y++) {
    for(uint x = 0; x < IN_PITCH; x++) {
      uint32_t r = rng();
      uint16_t c;
      if(x >= f.w) c = r & 0x7fff;
      else if(f.gradient) {
        uint R = x * 31 / (f.w - 1), G = y * 31 / (f.h - 1), B = (x + y) * 31 / (f.w + f.h - 2);
        c = R | G << 5 | B << 10;
        if((r >> 20) % 16 == 0) c ^= 1 << ((r >> 8) % 15);  // sparse noise
      } else {
        switch((r >> 8) % 5) {
        case 0: c = r & 0x7fff; break;
        case 1: c = x ? v[y * IN_PITCH + x - 1] : pal[(r >> 16) & 7]; break;
        case 2: c = y ? v[(y - 1) * IN_PITCH + x] : pal[(r >> 16) & 7]; break;
        default: c = pal[(r >> 16) & 7]; break;
        }
      }
      v[y * IN_PITCH + x] = c;
    }
  }
  return v;
}

static uint32_t testPalette(uint32_t i) { return ((i * 2654435761u) ^ (i << 7)) & 0xffffff; }

static uint64_t fnv(const uint32_t* d, size_t n) {
  uint64_t h = 0xcbf29ce484222325ull;
  for(size_t i = 0; i < n; i++) for(int b = 0; b < 4; b++) { h ^= (d[i] >> (b * 8)) & 0xff; h *= 0x100000001b3ull; }
  return h;
}

int main(int argc, char** argv) {
  bool dump = argc >= 3 && std::string(argv[1]) == "dump";
  std::vector<uint32_t> palette(32768);
  for(uint32_t i = 0; i < 32768; i++) palette[i] = testPalette(i);
  std::vector<std::vector<uint16_t>> inputs;
  for(auto& f : frames) inputs.push_back(makeFrame(f));

  for(uint fi = 0; fi < sizeof(filters) / sizeof(filters[0]); fi++) {
    auto& F = filters[fi];
    for(uint ni = 0; ni < sizeof(frames) / sizeof(frames[0]); ni++) {
      auto& fr = frames[ni];
      if(fr.w > F.maxw || fr.h > F.maxh) continue;
      uint ow = fr.w, oh = fr.h;
      F.size(ow, oh);
      uint outpitch = ow + 3;
      std::vector<uint32_t> out(outpitch * oh, 0xdeadbeef);
      F.render(palette.data(), out.data(), outpitch * 4, inputs[ni].data(), IN_PITCH * 2, fr.w, fr.h);
      printf("%u %u %ux%u %016llx\n", fi, ni, ow, oh, (unsigned long long)fnv(out.data(), out.size()));
      if(dump) {
        char path[1024];
        snprintf(path, sizeof path, "%s/f%02u_n%u.bin", argv[2], fi, ni);
        FILE* fp = fopen(path, "wb"); fwrite(out.data(), 4, out.size(), fp); fclose(fp);
      }
    }
  }
  return 0;
}
