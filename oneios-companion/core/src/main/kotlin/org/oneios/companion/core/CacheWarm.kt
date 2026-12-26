package org.oneios.companion.core

/**
 * Shader cache handling for iKernel. The persistent caches are Turnip's `mesa_shader_cache*` and Reims' `reims-vgpu-*`
 * under [Paths.GPU_CACHE_BASE]. A PC cannot precompile them (keys depend on driver build, GPU and render state),
 * so the tools are: look at them, back them up after a warm-up tour, put them back, and park them for a cold-vs-warm measurement.
 * Backup, restore and delete refuse while a session is open. Never test that with `pgrep -f`: the script's own `sh -c` line matches.
 */
object CacheWarm {
    private val base = Shell.quote(Paths.GPU_CACHE_BASE)
    private val backups = Shell.quote(Paths.GPU_BACKUP_BASE)
    private val NOT_RUNNING = StageScripts.NO_SESSION
    private val LABEL = Regex("^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$")
    private const val KEEP_FREE_KB = 1_048_576

    /** Refuses when copying [what] would leave less than 1 GB free: iOS itself needs room to run. */
    private fun space(what: String) =
        "need=\$(du -sk $what 2>/dev/null | awk '{n += \$1} END {print n + 0}')\nfree=\$(df -k ${Shell.quote(Paths.STAGE)} | tail -n 1 | awk '{print \$4}')\n" +
            "[ \$((free - need)) -ge $KEEP_FREE_KB ] || { echo \"@@REFUSED not enough free space: this needs \$((need / 1024 + 1024)) MB, and \$((free / 1024)) MB is free\"; exit 3; }\n"

    /**
     * The build identity a cache is only valid for (Mesa/Turnip's cache key holds the driver build,
     * the GPU name and the driver debug flags; metal2vulkan's records hold the driver identity too). One line per fact, sorted,
     * so two fingerprints are equal exactly when the text is equal: every GPU driver / host binary found under the stage with
     * its short sha256, the GPU model, and the config words that reach the driver. A missing file is
     * simply absent from both sides, never an error. Only the runtime is searched: the iOS tree beside it is huge. `¤` stands for a dollar sign here (Kotlin would read it as a template).
     */
    private val FP_FN: String = (
        "fp() {\n" +
        "  S=${Shell.quote(Paths.STAGE)}\n" +
        "  find \"¤S/runtime\" \"¤S/bin\" -maxdepth 4 -type f \\( -name 'libvulkan_freedreno*' -o -name 'libreims_vgpu*' -o -name 'gpu-host' \\) 2>/dev/null | sort | while read -r f; do\n" +
        "    [ -L \"¤f\" ] && continue\n" +
        "    echo \"file ¤{f#\"¤S\"/} ¤(sha256sum < \"¤f\" | cut -c1-16)\"\n" +
        "  done\n" +
        "  echo \"gpu ¤(cat /sys/class/kgsl/kgsl-3d0/gpu_model 2>/dev/null)\"\n" +
        "  if [ -f \"¤S/${Paths.CONF}\" ]; then grep -E '^(sheng-tu-debug|oneios-sysmem|ikernel-gpu-env)=' \"¤S/${Paths.CONF}\" | sort | sed 's/^/conf /'; fi\n" +
        "}\n"
    ).replace('¤', '$')

    val tour: List<String> = listOf(
        "Open and close Settings, Messages, Safari, Photos, Files, Notes",
        "Pull down Control Center and Notification Center",
        "Open the keyboard in an app and switch to emoji",
        "Scroll a long web page in Safari",
        "Rotate the screen if the app allows it",
        "Open the App Switcher and swipe between three apps",
        "Return to One UI, then run Back up caches",
    )

    fun status(): RootScript = RootScript(
        "for d in $base/mesa_shader_cache* $base/reims-vgpu-*; do [ -d \"\$d\" ] && [ ! -L \"\$d\" ] && du -sk \"\$d\" | awk '{print \"@@CACHE \" \$2 \" \" \$1 \"KiB\"}'; done\n" +
            "ls -1 $backups 2>/dev/null | sed 's/^/@@BACKUP /'\n" +
            FP_FN + "cur=\$(fp)\n" +
            "for b in $backups/*; do [ -d \"\$b\" ] || continue; n=\${b##*/}; if [ -f \"\$b/fingerprint.txt\" ]; then " +
            "if [ \"\$cur\" = \"\$(cat \"\$b/fingerprint.txt\")\" ]; then v=match; else v=mismatch; fi; else v=none; fi; echo \"@@BACKUPFP \$n \$v\"; done\n"
    )

    fun backup(label: String): RootScript {
        require(LABEL.matches(label)) { "Use letters, digits, dots, dashes and underscores, starting with a letter or digit." }
        val dst = Shell.quote("${Paths.GPU_BACKUP_BASE}/$label")
        return RootScript(NOT_RUNNING + "umask 077\n[ ! -e $dst ] || { echo \"@@REFUSED backup $label exists\"; exit 3; }\n" + space("$base/mesa_shader_cache* $base/reims-vgpu-*") + "mkdir -p $dst || exit 2\n" +
            "for d in $base/mesa_shader_cache* $base/reims-vgpu-*; do [ -d \"\$d\" ] && [ ! -L \"\$d\" ] && { cp -a \"\$d\" $dst/ || { echo \"@@FAILED could not copy \$d\"; exit 2; }; }; done\n" +
            FP_FN + "fp > $dst/fingerprint.txt\n" +
            "ls -1 $dst | sed 's/^/@@SAVED /'\n")
    }

    /** Puts a backup back. The current caches are parked beside it (`<label>.replaced-<time>`), never deleted. */
    fun restore(label: String, force: Boolean = false): RootScript {
        require(LABEL.matches(label)) { "bad label" }
        val src = Shell.quote("${Paths.GPU_BACKUP_BASE}/$label")
        val check = if (force) "echo \"@@NOTE restoring without a fingerprint match (forced)\"\n" else
            FP_FN + "cur=\$(fp)\n" +
            "if [ ! -f $src/fingerprint.txt ]; then echo \"@@REFUSED backup $label has no fingerprint (made before the check), so it cannot be matched to this build\"; exit 3; fi\n" +
            "if [ \"\$cur\" != \"\$(cat $src/fingerprint.txt)\" ]; then echo \"@@REFUSED the caches in $label are for another GPU driver or build; restoring them would not help\"; " +
            "echo \"@@FP-NOW\"; echo \"\$cur\"; echo \"@@FP-SAVED\"; cat $src/fingerprint.txt; exit 3; fi\n"
        return RootScript(NOT_RUNNING + "umask 077\n[ -d $src ] || { echo \"@@REFUSED no backup $label\"; exit 3; }\n" + check + space(src) +
            "park=$backups/$label.replaced-\$(date +%s)\nmkdir -p \"\$park\" || exit 2\n" +
            "for d in $base/mesa_shader_cache* $base/reims-vgpu-*; do [ -d \"\$d\" ] && [ ! -L \"\$d\" ] && mv \"\$d\" \"\$park/\"; done\n" +
            "for d in $src/*; do [ -d \"\$d\" ] && cp -a \"\$d\" $base/; done\necho \"@@RESULT restored $label\"\n")
    }

    /** Deletes one backup, or one set of caches a restore put aside. */
    fun delete(label: String): RootScript {
        require(LABEL.matches(label)) { "bad label" }
        val dst = Shell.quote("${Paths.GPU_BACKUP_BASE}/$label")
        return RootScript(NOT_RUNNING + "[ -d $dst ] && [ ! -L $dst ] || { echo \"@@REFUSED no backup $label\"; exit 3; }\nrm -r $dst || exit 2\necho \"@@RESULT deleted $label\"\n")
    }

    /** The existing PC-side measurement helper, for reference in the UI: `oneios-tool phone ikernel cold-gpu-cache [--restore]`. */
    const val PC_COLD_COMMAND = "oneios-tool phone ikernel cold-gpu-cache"
}
