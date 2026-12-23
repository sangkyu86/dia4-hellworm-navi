// Only called after Rust has checked AVX2/FMA support and all slice bounds.
#include <immintrin.h>
#include <cstddef>
#include <cmath>

// Eight independent cell averages. The last group overlaps its predecessor
// when the grid width is not a multiple of eight.
template<bool Clean>
static void grid_impl(const unsigned char* rgba, int width, int height,
                           int cols, int rows, float* values, float* valid) {
    const auto byte = _mm256_set1_epi32(255);
    const auto one = _mm256_set1_ps(1.f);
    for (int block = 0; block < cols; block += 8) {
        const int start = block + 8 > cols ? cols - 8 : block;
        int begin[8], step[8], count[8], samples = 0;
        for (int lane = 0; lane < 8; ++lane) {
            const int col = start + lane;
            begin[lane] = col * width / cols;
            const int span = (col + 1) * width / cols - begin[lane];
            step[lane] = span >= 4 ? span / 4 : 1;
            count[lane] = (span + step[lane] - 1) / step[lane];
            if (samples < count[lane]) samples = count[lane];
        }
        const auto first = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(begin));
        const auto dx = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(step));
        const auto length = _mm256_loadu_si256(reinterpret_cast<const __m256i*>(count));
        for (int row = 0; row < rows; ++row) {
            const int begin_y = row * height / rows;
            const int end_y = (row + 1) * height / rows;
            const int dy = end_y - begin_y >= 4 ? (end_y - begin_y) / 4 : 1;
            auto sum = _mm256_setzero_ps();
            auto good = _mm256_setzero_si256();
            for (int y = begin_y; y < end_y; y += dy) {
                auto x = first;
                const int* pixels = reinterpret_cast<const int*>(rgba + size_t(y)*width*4);
                for (int k = 0; k < samples; ++k) {
                    const auto active = _mm256_cmpgt_epi32(length, _mm256_set1_epi32(k));
                    const auto pixel = _mm256_mask_i32gather_epi32(_mm256_setzero_si256(),pixels,x,active,4);
                    x = _mm256_add_epi32(x,dx);
                    const auto r = _mm256_and_si256(pixel,byte);
                    const auto g = _mm256_and_si256(_mm256_srli_epi32(pixel,8),byte);
                    const auto b = _mm256_and_si256(_mm256_srli_epi32(pixel,16),byte);
                    const auto lo = _mm256_min_epi32(r,_mm256_min_epi32(g,b));
                    const auto hi = _mm256_max_epi32(r,_mm256_max_epi32(g,b));
                    const auto saturated = _mm256_cmpgt_epi32(_mm256_mullo_epi32(hi,_mm256_set1_epi32(19)),
                                                            _mm256_mullo_epi32(lo,_mm256_set1_epi32(50)));
                    const auto red = _mm256_mul_ps(_mm256_cvtepi32_ps(r),_mm256_set1_ps(.299f));
                    const auto green = _mm256_mul_ps(_mm256_cvtepi32_ps(g),_mm256_set1_ps(.587f));
                    const auto blue = _mm256_mul_ps(_mm256_cvtepi32_ps(b),_mm256_set1_ps(.114f));
                    const auto luma = _mm256_add_ps(_mm256_add_ps(red,green),blue);
                    const auto range = _mm256_and_ps(_mm256_cmp_ps(luma,_mm256_set1_ps(9.f),_CMP_GE_OQ),
                                                     _mm256_cmp_ps(luma,_mm256_set1_ps(232.f),_CMP_LE_OQ));
                    const auto icon = _mm256_and_ps(_mm256_castsi256_ps(saturated),
                                                     _mm256_cmp_ps(luma,_mm256_set1_ps(70.f),_CMP_GT_OQ));
                    auto keep = _mm256_castps_si256(_mm256_andnot_ps(icon,range));
                    if (Clean) {
                        const auto bright = _mm256_cmpgt_epi32(hi,_mm256_set1_epi32(221));
                        const auto marker = _mm256_and_si256(
                            _mm256_cmpgt_epi32(hi,_mm256_set1_epi32(134)),
                            _mm256_cmpgt_epi32(_mm256_sub_epi32(hi,lo),_mm256_set1_epi32(89)));
                        keep = _mm256_andnot_si256(_mm256_or_si256(bright,marker),keep);
                    }
                    sum = _mm256_add_ps(sum,Clean ? _mm256_and_ps(luma,_mm256_castsi256_ps(keep)) : luma);
                    good = _mm256_sub_epi32(good,keep);
                }
            }
            const auto n = _mm256_mullo_epi32(length,_mm256_set1_epi32((end_y-begin_y+dy-1)/dy));
            const auto bad = _mm256_cmpgt_epi32(_mm256_mullo_epi32(n,_mm256_set1_epi32(3)),
                                                 _mm256_mullo_epi32(good,_mm256_set1_epi32(5)));
            const auto divisor = Clean ? _mm256_max_epi32(good,_mm256_set1_epi32(1)) : n;
            _mm256_storeu_ps(values+row*cols+start,_mm256_div_ps(sum,_mm256_cvtepi32_ps(divisor)));
            _mm256_storeu_ps(valid+row*cols+start,_mm256_andnot_ps(_mm256_castsi256_ps(bad),one));
        }
    }
}

extern "C" void rgba_grid(const unsigned char* rgba, int width, int height,
                           int cols, int rows, float* values, float* valid, int clean) {
    if (clean) grid_impl<true>(rgba,width,height,cols,rows,values,valid);
    else grid_impl<false>(rgba,width,height,cols,rows,values,valid);
}

static float sum8(__m256 v) {
    auto halves = _mm_add_ps(_mm256_castps256_ps128(v), _mm256_extractf128_ps(v, 1));
    auto pairs = _mm_add_ps(halves, _mm_movehl_ps(halves, halves));
    return _mm_cvtss_f32(_mm_add_ss(pairs, _mm_shuffle_ps(pairs, pairs, 0x55)));
}

// The screen high-pass filter has already zeroed masked samples.
extern "C" float world_correlation(const float* screen, const float* mask,
        const float* terrain, size_t stride, size_t ref_stride, size_t width,
        size_t height, size_t row_step, float minimum) {
    auto n = _mm256_setzero_ps();
    auto a = n, b = n, aa = n, bb = n, ab = n;
    const auto tail = _mm256_cmpgt_epi32(_mm256_set1_epi32(int(width % 8)),
                                         _mm256_setr_epi32(0,1,2,3,4,5,6,7));
    auto add = [&](__m256 x, __m256 y, __m256 m) {
        const auto z = _mm256_mul_ps(y, m);
        n = _mm256_add_ps(n, m);
        a = _mm256_add_ps(a, x);
        b = _mm256_add_ps(b, z);
        aa = _mm256_fmadd_ps(x, x, aa);
        bb = _mm256_fmadd_ps(z, z, bb);
        ab = _mm256_fmadd_ps(x, y, ab);
    };
    for (size_t row = row_step / 2; row < height; row += row_step) {
        const auto* s = screen + row * stride;
        const auto* m = mask + row * stride;
        const auto* t = terrain + row * ref_stride;
        size_t j = 0;
        for (; j + 8 <= width; j += 8)
            add(_mm256_loadu_ps(s+j), _mm256_loadu_ps(t+j), _mm256_loadu_ps(m+j));
        if (j < width)
            add(_mm256_maskload_ps(s+j, tail), _mm256_maskload_ps(t+j, tail),
                _mm256_maskload_ps(m+j, tail));
    }
    const double count = sum8(n);
    if (count * row_step < minimum) return NAN;
    const double x = sum8(a), y = sum8(b);
    const double vx = count * sum8(aa) - x*x, vy = count * sum8(bb) - y*y;
    if (vx <= 1e-9 || vy <= 1e-9) return NAN;
    return float((count * sum8(ab) - x*y) / std::sqrt(vx*vy));
}

struct Sample {
    unsigned offset;
    float value;
};

// Evaluate sixteen neighbouring origins together. For step two, split the
// even and odd columns of adjacent blocks using unaligned, in-bounds loads.
extern "C" void patch_scores(const float* terrain, size_t stride, const Sample* samples,
        size_t count, int step, size_t cols, size_t rows, float* output) {
    const auto scale = _mm256_set1_ps(1.f / float(count));
    for (size_t row = 0; row < rows; ++row) {
        const float* line = terrain + row * step * stride;
        size_t col = 0;
        for (;;) {
            const size_t start = col + 16 <= cols ? col : cols - 16;
            const auto* base = line + start * step;
            auto a = _mm256_setzero_ps();
            auto b = a, aa = a, bb = a, ax = a, bx = a;
            for (size_t i = 0; i < count; ++i) {
                const auto* p = base + samples[i].offset;
                auto x = _mm256_loadu_ps(p);
                auto y = _mm256_loadu_ps(p + 8);
                if (step == 2) {
                    // The last load ends at offset 30, the final sampled column.
                    const auto u = _mm256_loadu_ps(p + 16);
                    const auto v = _mm256_loadu_ps(p + 23);
                    x = _mm256_shuffle_ps(x, y, _MM_SHUFFLE(2,0,2,0));
                    y = _mm256_shuffle_ps(u, v, _MM_SHUFFLE(3,1,2,0));
                }
                auto k = _mm256_set1_ps(samples[i].value);
                a = _mm256_add_ps(a, x);
                b = _mm256_add_ps(b, y);
                aa = _mm256_fmadd_ps(x, x, aa);
                bb = _mm256_fmadd_ps(y, y, bb);
                ax = _mm256_fmadd_ps(x, k, ax);
                bx = _mm256_fmadd_ps(y, k, bx);
            }
            auto score = [&](const __m256 sum, const __m256 sq, const __m256 cross) {
                auto var = _mm256_fnmadd_ps(sum, _mm256_mul_ps(sum, scale), sq);
                auto r = _mm256_mul_ps(cross, _mm256_rsqrt_ps(var));
                if (step == 2) r = _mm256_castpd_ps(_mm256_permute4x64_pd(_mm256_castps_pd(r), 0xd8));
                return r;
            };
            _mm256_storeu_ps(output + start, score(a, aa, ax));
            _mm256_storeu_ps(output + start + 8, score(b, bb, bx));
            col += 16;
            if (col >= cols) break;
        }
        output += cols;
    }
}
