// Minimal shim replacing bsnes <emulator/emulator.hpp> for the filter reference harness.
// Provides only what bsnes/filter/*.cpp use: fixed-width ints, `uint`, malloc/free, math.
#pragma once
#include <stdint.h>
#include <stdlib.h>
#include <math.h>
#include <assert.h>
using uint = unsigned int;
