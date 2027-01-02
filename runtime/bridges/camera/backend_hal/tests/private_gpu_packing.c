// SPDX-License-Identifier: MIT
// Optional, host-only GLES3 fixture for the production packing shaders. This replaces only the
// external sampler with a 2D texture containing Y, Cb, Cr in RGB. It does NOT test Android import,
// HAL color/geometry/orientation, or device throughput. Run from this file's parent (backend_hal):
//   cc -std=c11 -Wall -Wextra -Werror tests/private_gpu_packing.c -lEGL -lGLESv2 -lm -o /tmp/check-pack
//   EGL_PLATFORM=surfaceless /tmp/check-pack private_gpu.vert private_gpu.frag
#include <EGL/egl.h>
#include <GLES3/gl3.h>
#include <assert.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef NDEBUG
#error This standalone fixture uses assertions and must run without NDEBUG
#endif

static char *read_shader(const char *path) {
    FILE *f = fopen(path, "rb");
    assert(f);
    assert(fseek(f, 0, SEEK_END) == 0);
    long n = ftell(f);
    assert(n > 0 && n < 65536);
    rewind(f);
    char *s = calloc(1, (size_t)n + 1);
    assert(s && fread(s, 1, (size_t)n, f) == (size_t)n && fclose(f) == 0);
    return s;
}

static GLuint compile(GLenum stage, const char *source) {
    GLuint h = glCreateShader(stage);
    glShaderSource(h, 1, &source, NULL);
    glCompileShader(h);
    GLint ok = 0;
    glGetShaderiv(h, GL_COMPILE_STATUS, &ok);
    if (!ok) {
        char err[512];
        glGetShaderInfoLog(h, sizeof err, NULL, err);
        fprintf(stderr, "shader error: %s\n", err);
        exit(2);
    }
    return h;
}

static GLuint packing_program(const char *vert, const char *frag) {
    char *v = read_shader(vert), *f = read_shader(frag);
    const char *original = "__samplerExternal2DY2YEXT", *surrogate = "sampler2D";
    char *ext = strstr(f, "#extension GL_EXT_YUV_target : require");
    char *type = strstr(f, original);
    assert(ext && strchr(ext, '\n') && type);
    memset(ext, ' ', (size_t)(strchr(ext, '\n') - ext));
    memset(type, ' ', strlen(original));
    memcpy(type, surrogate, strlen(surrogate));
    GLuint p = glCreateProgram();
    GLuint vs = compile(GL_VERTEX_SHADER, v), fs = compile(GL_FRAGMENT_SHADER, f);
    free(v);
    free(f);
    glAttachShader(p, vs);
    glAttachShader(p, fs);
    glDeleteShader(fs);
    glDeleteShader(vs);
    glLinkProgram(p);
    GLint linked = 0;
    glGetProgramiv(p, GL_LINK_STATUS, &linked);
    assert(linked);
    return p;
}

enum { W = 16, H = 8, TW = W / 4, TH = H * 3 / 2 };

static void check_packing(GLuint p) {
    uint8_t src[H][W][4];
    for (int y = 0; y < H; ++y) {
        for (int x = 0; x < W; ++x) {
            src[y][x][0] = (11 * x + 23 * y) % 256;
            src[y][x][1] = (33 * (x / 2) + 57 * (y / 2)) % 256;
            src[y][x][2] = 255 - src[y][x][1];
            src[y][x][3] = 255;
        }
    }

    GLuint tex, rb, fb;
    glGenTextures(1, &tex);
    glBindTexture(GL_TEXTURE_2D, tex);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, W, H, 0, GL_RGBA, GL_UNSIGNED_BYTE, src);
    glGenFramebuffers(1, &fb);
    glBindFramebuffer(GL_FRAMEBUFFER, fb);
    glGenRenderbuffers(1, &rb);
    glBindRenderbuffer(GL_RENDERBUFFER, rb);
    glRenderbufferStorage(GL_RENDERBUFFER, GL_RGBA8, TW, TH);
    glFramebufferRenderbuffer(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, rb);
    assert(glCheckFramebufferStatus(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE);
    glViewport(0, 0, TW, TH);
    glDisable(GL_DITHER);
    glUseProgram(p);
    glUniform1i(glGetUniformLocation(p, "frame_height"), H);
    glUniform1i(glGetUniformLocation(p, "camera"), 0);

    for (int limited = 0; limited <= 1; ++limited) {
        float m[16] = {0};
        m[0] = limited ? 255.f / 219.f : 1.f;
        m[5] = m[10] = limited ? 255.f / 224.f : 1.f;
        m[12] = limited ? -16.f / 219.f : 0.f;
        m[13] = m[14] = (128.f / 255.f) * (1.f - m[5]);
        m[15] = 1.f;
        glUniformMatrix4fv(glGetUniformLocation(p, "to_full601"), 1, GL_FALSE, m);
        glDrawArrays(GL_TRIANGLES, 0, 3);
        assert(glGetError() == GL_NO_ERROR);
        uint8_t bytes[W * H * 3 / 2];
        glReadPixels(0, 0, TW, TH, GL_RGBA, GL_UNSIGNED_BYTE, bytes);
        assert(glGetError() == GL_NO_ERROR);
        for (size_t i = 0; i < sizeof bytes; ++i) {
            size_t channel = i < W * H ? 0 : 1 + i % 2;
            size_t x = i % W, y = i / W;
            if (channel) { x -= x % 2; y = (y - H) * 2; }
            double value = src[y][x][channel];
            if (limited) value = channel ? 128 + (value - 128) * 255. / 224. : (value - 16) * 255. / 219.;
            int want = (int)lround(fmin(255, fmax(0, value)));
            if (abs(want - bytes[i]) > limited) {
                fprintf(stderr, "range=%d index=%zu got=%u want=%d\n", limited, i, bytes[i], want);
                exit(3);
            }
        }
    }
    glDeleteTextures(1, &tex);
    glDeleteFramebuffers(1, &fb);
    glDeleteRenderbuffers(1, &rb);
}

int main(int argc, char **argv) {
    assert(argc == 3);
    EGLDisplay d = eglGetDisplay(EGL_DEFAULT_DISPLAY);
    assert(d != EGL_NO_DISPLAY && eglInitialize(d, NULL, NULL));
    const EGLint at[] = {EGL_SURFACE_TYPE, EGL_PBUFFER_BIT, EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT, EGL_NONE};
    EGLConfig cfg;
    EGLint n;
    assert(eglChooseConfig(d, at, &cfg, 1, &n) && n == 1);
    const EGLint ct[] = {EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE};
    const EGLint pt[] = {EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE};
    EGLContext ctx = eglCreateContext(d, cfg, EGL_NO_CONTEXT, ct);
    EGLSurface surf = eglCreatePbufferSurface(d, cfg, pt);
    assert(ctx != EGL_NO_CONTEXT && surf != EGL_NO_SURFACE && eglMakeCurrent(d, surf, surf, ctx));
    GLuint program = packing_program(argv[1], argv[2]);
    check_packing(program);
    printf("%s: identity (exact) + limited-range (±1) YUV packing passed; surrogate source\n", glGetString(GL_RENDERER));
    glDeleteProgram(program);
    eglMakeCurrent(d, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
    eglDestroyContext(d, ctx);
    eglDestroySurface(d, surf);
    eglTerminate(d);
    return 0;
}
