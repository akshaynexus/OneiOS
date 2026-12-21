/*
 * adi_probe.c — Phase B1 isolated ARM64 Android compatibility harness for Apple's
 * Android ADI libraries (libCoreADI.so and libstoreservicescore.so).
 *
 * Built with Android NDK r28c (aarch64-linux-android30-clang) and dynamically linked
 * against Android's legitimate runtime linker (/system/bin/linker64) and libdl.so.
 *
 * Strictly read-only / non-forging validation:
 *   - Loads libCoreADI.so and libstoreservicescore.so via dlopen(RTLD_NOW).
 *   - Verifies exported ADI / FairPlay / Anisette symbols via dlsym().
 *   - Optionally tests JNI_OnLoad() with an instrumented minimal JavaVM stub when
 *     explicitly passed --call-jni-onload.
 *   - Never extracts credentials, tokens, or private keys; never spoofs device IDs;
 *     never claims Apple ID sign-in works from library loading alone.
 */

#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Minimal JNI JavaVM interface stub to observe whether JNI_OnLoad touches JavaVM*. */
static int stub_jni_callback(void) {
  fprintf(stderr, "adi-probe: note: JNI_OnLoad invoked a JavaVM method (real ART JavaVM required)\n");
  return -1; /* JNI_ERR */
}

typedef int (*jni_onload_fn)(void *vm, void *reserved);

static int probe_symbol(void *handle, const char *lib, const char *sym) {
  dlerror();
  void *addr = dlsym(handle, sym);
  const char *err = dlerror();
  if (!addr || err) {
    printf("adi-probe:   dlsym(%s, %s) -> MISSING (%s)\n", lib, sym, err ? err : "null");
    return 0;
  }
  printf("adi-probe:   dlsym(%s, %s) -> OK\n", lib, sym);
  return 1;
}

int main(int argc, char **argv) {
  if (argc < 2) {
    fprintf(stderr, "usage: oneios-adi-probe <lib_arm64_dir> [--call-jni-onload]\n");
    return 2;
  }
  const char *dir = argv[1];
  int call_jni = (argc >= 3 && strcmp(argv[2], "--call-jni-onload") == 0);

  char adi_path[1024];
  char ssc_path[1024];
  if (snprintf(adi_path, sizeof adi_path, "%s/libCoreADI.so", dir) >= (int)sizeof adi_path ||
      snprintf(ssc_path, sizeof ssc_path, "%s/libstoreservicescore.so", dir) >= (int)sizeof ssc_path) {
    fprintf(stderr, "adi-probe: path too long\n");
    return 2;
  }

  printf("adi-probe: Phase B1 Android linker64 validation (dir=%s)\n", dir);

  /* 1. Load libCoreADI.so via Android's native linker64 (RTLD_NOW verifies all 549 rela + 2 plt). */
  dlerror();
  void *h_adi = dlopen(adi_path, RTLD_NOW | RTLD_LOCAL);
  if (!h_adi) {
    fprintf(stderr, "adi-probe: dlopen(libCoreADI.so) FAILED: %s\n", dlerror());
    return 1;
  }
  printf("adi-probe: dlopen(libCoreADI.so, RTLD_NOW) -> OK\n");

  int ok = 1;
  ok &= probe_symbol(h_adi, "libCoreADI.so", "JNI_OnLoad");

  if (call_jni) {
    jni_onload_fn fn = (jni_onload_fn)dlsym(h_adi, "JNI_OnLoad");
    if (fn) {
      void *vtable[16];
      for (int i = 0; i < 16; i++) vtable[i] = (void *)stub_jni_callback;
      void *fake_vm = (void *)vtable;
      int rv = fn(&fake_vm, NULL);
      printf("adi-probe: libCoreADI.so JNI_OnLoad() returned %d (0x%x)\n", rv, (unsigned)rv);
    }
  }

  /* 2. Load libstoreservicescore.so via Android's native linker64 (requires LD_LIBRARY_PATH=<dir>). */
  dlerror();
  void *h_ssc = dlopen(ssc_path, RTLD_NOW | RTLD_LOCAL);
  if (!h_ssc) {
    fprintf(stderr, "adi-probe: dlopen(libstoreservicescore.so) FAILED: %s\n", dlerror());
    dlclose(h_adi);
    return 1;
  }
  printf("adi-probe: dlopen(libstoreservicescore.so, RTLD_NOW) -> OK\n");

  /* Verify documented storeservicescore C++ ADI/Anisette entry points. */
  const char *ssc_syms[] = {
      "_ZN17storeservicescore8FairPlay23setLibraryDirectoryPathERKNSt6__ndk112basic_stringIcNS1_11char_traitsIcEENS1_9allocatorIcEEEE",
      "_ZN17storeservicescore8FairPlay20setFileDirectoryPathERKNSt6__ndk112basic_stringIcNS1_11char_traitsIcEENS1_9allocatorIcEEEE",
      "_ZN17storeservicescore8FairPlay15anisetteRequestERNSt6__ndk110shared_ptrINS_12FairPlayDataEEES5_",
      "_ZNK17storeservicescore22AnisetteProtocolAction21_provisionWithContextERKNSt6__ndk110shared_ptrINS_14RequestContextEEE",
      "_ZNK17storeservicescore22AnisetteProtocolAction23_syncMachineWithContextERKNSt6__ndk110shared_ptrINS_14RequestContextEEERNS1_12basic_stringIcNS1_11char_traitsIcEENS1_9allocatorIcEEEE",
  };
  for (size_t i = 0; i < sizeof(ssc_syms) / sizeof(ssc_syms[0]); i++) {
    ok &= probe_symbol(h_ssc, "libstoreservicescore.so", ssc_syms[i]);
  }

  dlclose(h_ssc);
  dlclose(h_adi);
  printf("adi-probe: complete (all_symbols_ok=%d, provisioning_verified=0)\n", ok);
  return ok ? 0 : 1;
}
