// Tests for model.scad: the numbers the ring promises. Every assert() must hold; run them from the Tests section or with `test`.
include <model.scad>

assert(ring_size_mm >= 14 && ring_size_mm <= 24, "ring size is a real finger size");
assert(band_thick >= 1.2, "band at least 1.2 mm thick (casting)");
assert(band_width >= 1.5, "band at least 1.5 mm wide");
assert(ring_size_mm + 2 * band_thick > ring_size_mm, "outer diameter is larger than the inner one");
