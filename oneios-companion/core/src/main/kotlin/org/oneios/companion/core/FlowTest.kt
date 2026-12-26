package org.oneios.companion.core

private var failures = 0
private fun check(name: String, cond: Boolean) { if (!cond) { failures++; println("FAIL: $name") } else println("ok:   $name") }

/** A fake phone: answers by what the script text contains, records every script it was asked to run. */
private class Fake(val answers: List<Pair<String, ExecResult>>) : RootExec {
    val ran = ArrayList<String>()
    override fun run(script: RootScript, onLine: (String) -> Unit): ExecResult {
        ran += script.text
        return answers.firstOrNull { script.text.contains(it.first) }?.second ?: ExecResult(0, "")
    }
}
private fun ok(out: String = "") = ExecResult(0, out)
private val CONF = "gpu=auto\ndisplay=drm\nsession-mode=takeover\n"
private fun phone(uid: String = "0", conf: String = CONF, stage: ExecResult = ok("@@RESULT stage ok\n"), ls: String = "", extra: List<Pair<String, ExecResult>> = emptyList()) =
    Fake(extra + listOf(
        "id -u" to ok("@@RESULT uid $uid\n"),
        "oneios_root.sh not found" to stage,
        // first match wins: the cache status script also contains "cat " (it reads fingerprints), so it must come before it
        "du -sk" to ok("@@CACHE /data/local/tmp/oneios/data/.cache/reims-vgpu-rt 20480KiB\n"),
        "cat " to ok(conf),
        "ls -l" to ok(ls),
        "switch \"\$V\"" to ok("@@RESULT versionCode 4042 oneos-app\n@@OK switch\n"),
    ))
private fun states(l: List<Stage>) = l.associate { it.id to it.state }

fun main() {
    // --- happy path
    var f = phone()
    var updates = 0
    var r = SwitchFlow(f).run(SwitchOptions(), { updates++ })
    check("flow: every stage done or skipped", r.all { it.state == StageState.DONE || it.state == StageState.SKIPPED })
    check("flow: switch ran last and only once", f.ran.last().contains("switch \"\$V\" 1 takeover ikernel") && f.ran.count { it.contains("switch \"\$V\"") } == 1)
    check("flow: queue skipped when nothing is queued", states(r)[Stages.QUEUE] == StageState.SKIPPED)
    check("flow: reported progress", updates >= 6)
    check("flow: cache sizes in the detail", r.first { it.id == Stages.WARM }.detail.contains("reims-vgpu-rt"))

    // --- no root: nothing after it runs
    f = phone(uid = "2000")
    r = SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: no root fails the first stage", states(r)[Stages.ROOT] == StageState.FAILED)
    check("flow: no root runs nothing else", f.ran.none { it.contains("switch \"\$V\"") || it.contains("xnuhost.conf") || it.contains("pgrep") })
    check("flow: no root leaves the rest pending", states(r)[Stages.SWITCH] == StageState.PENDING)

    // --- missing stage
    f = phone(stage = ok("@@REFUSED oneios_root.sh not found in /data/local/tmp/oneios: run the deploy with the OneOS app first\n"))
    r = SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: missing stage fails with the reason", states(r)[Stages.STAGE] == StageState.FAILED && r.first { it.id == Stages.STAGE }.detail.contains("run the deploy"))
    check("flow: missing stage does not switch", f.ran.none { it.contains("switch \"\$V\"") })

    // --- ikernel needs display=drm
    f = phone(conf = "display=sf\n")
    r = SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: ikernel + display=sf is refused", states(r)[Stages.FLAGS] == StageState.FAILED && f.ran.none { it.contains("switch \"\$V\"") })
    f = phone(conf = "display=sf\n")
    r = SwitchFlow(f).run(SwitchOptions(engine = Engine.XNU, mode = SessionMode.HOSTED), {})
    check("flow: xnu hosted accepts display=sf and runs hosted xnu", states(r)[Stages.SWITCH] == StageState.DONE && f.ran.last().contains("hosted xnu"))
    f = phone(conf = "gpu=auto\n")
    r = SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: display not set is a note, not a failure", states(r)[Stages.FLAGS] == StageState.DONE && r.first { it.id == Stages.FLAGS }.detail.contains("not set"))
    f = phone(conf = "")
    r = SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: no changed settings yet: the switch still runs", states(r)[Stages.FLAGS] == StageState.DONE && states(r)[Stages.SWITCH] == StageState.DONE)

    // --- queued IPAs
    val ls = "total 8\n-rw------- 1 root root 1234 2026-12-18 05:28 a.ipa\n-rw------- 1 root root 22 2026-12-18 05:28 a.opts\n"
    f = phone(ls = ls)
    r = SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: queued IPAs but no folder -> skipped, switch still runs", states(r)[Stages.QUEUE] == StageState.SKIPPED && states(r)[Stages.SWITCH] == StageState.DONE)
    f = phone(ls = ls)
    r = SwitchFlow(f).run(SwitchOptions(guestOneiosDir = "/data/local/tmp/oneios/data/guest/oneios"), {})
    check("flow: queued IPAs with a folder are delivered before the switch",
        states(r)[Stages.QUEUE] == StageState.DONE && f.ran.indexOfFirst { it.contains("ipa-inbox") && it.contains("mv ") } in 1 until f.ran.lastIndex)
    f = phone(ls = ls)
    val thrown = runCatching { SwitchFlow(f).run(SwitchOptions(guestOneiosDir = "/sdcard/evil"), {}) }
    check("flow: a guest folder outside the stage throws before anything moves", thrown.isFailure && f.ran.none { it.contains("mv ") })

    // --- the switch itself refuses (no versionCode)
    f = phone(extra = listOf("switch \"\$V\"" to ExecResult(3, "@@RESULT versionCode 1 companion\n@@REFUSED an iOS session is already running\n")))
    r = SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: a refused switch is FAILED with the reason", states(r)[Stages.SWITCH] == StageState.FAILED && r.first { it.id == Stages.SWITCH }.detail.contains("already running"))
    f = phone(extra = listOf("switch \"\$V\"" to ok("@@RESULT versionCode 1 companion\n")))
    r = SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: exit 0 without @@OK switch is not a success", states(r)[Stages.SWITCH] == StageState.FAILED)
    f = phone()
    SwitchFlow(f).run(SwitchOptions(ownVersionCode = 55), {})
    check("flow: the app's own versionCode reaches the switch script", f.ran.last().contains("V=55; SRC=companion"))

    // --- the bundled root script
    val bundled = BundledScript("/data/user/0/org.oneios.companion/cache/oneios_root.sh", "b".repeat(64))
    f = phone(extra = listOf("ROOTSCRIPT_CHECK" to ok("@@RESULT rootscript missing\n"), "ROOTSCRIPT_INSTALL" to ok("@@RESULT rootscript installed x\n")))
    r = SwitchFlow(f).run(SwitchOptions(bundledRootScript = bundled), {})
    check("flow: a missing root script is installed from the bundled copy, before the stage check",
        states(r)[Stages.SWITCH] == StageState.DONE && f.ran.indexOfFirst { it.contains("ROOTSCRIPT_INSTALL") } in 0 until f.ran.indexOfFirst { it.contains("oneios_root.sh not found") })
    f = phone(extra = listOf("ROOTSCRIPT_CHECK" to ok("@@RESULT rootscript present ${"c".repeat(64)}\n")))
    SwitchFlow(f).run(SwitchOptions(bundledRootScript = bundled), {})
    check("flow: a staged root script, even a different one, is never replaced", f.ran.none { it.contains("ROOTSCRIPT_INSTALL") })
    f = phone(extra = listOf("ROOTSCRIPT_CHECK" to ok("@@RESULT rootscript missing\n")))
    SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: no bundled copy, nothing is installed", f.ran.none { it.contains("ROOTSCRIPT_INSTALL") })
    f = phone(extra = listOf("ROOTSCRIPT_CHECK" to ok("@@RESULT rootscript missing\n"), "ROOTSCRIPT_INSTALL" to ExecResult(3, "@@REFUSED an iOS session is open: return to One UI first\n")))
    r = SwitchFlow(f).run(SwitchOptions(bundledRootScript = bundled), {})
    check("flow: a refused install fails the stage and nothing switches", states(r)[Stages.STAGE] == StageState.FAILED && f.ran.none { it.contains("switch \"\$V\"") })

    // --- su cannot start
    f = phone(extra = listOf("id -u" to ExecResult(null, "", "su could not be started: Permission denied")))
    r = SwitchFlow(f).run(SwitchOptions(), {})
    check("flow: su missing fails the root stage", states(r)[Stages.ROOT] == StageState.FAILED && r.first().detail.contains("su could not"))

    // --- helpers
    val q = IpaListing.parse(ls)
    check("listing: one ipa with its opts", q == listOf(QueuedIpa("a.ipa", 1234, true)))
    check("listing: ignores junk", IpaListing.parse("total 0\ndrwx------ 2 root root 4096 2026-12-18 05:28 sub\n-rw- 1 root root 1 2026-12-18 05:28 bad name.ipa\n").isEmpty())
    val rows = FlagRows.build(FlagSet.parse("display=sf\nmystery=1\n"), DeviceProfiles.s22u)
    check("rows: file keys first, in order", rows.take(2).map { it.name } == listOf("display", "mystery"))
    check("rows: differs from the S22U profile", rows[0].differsFromProfile && !rows[1].differsFromProfile)
    check("rows: unknown key is marked", !rows[1].known && rows[1].group == "Other")
    check("rows: unset known flags follow with null value", rows.any { it.name == "gpu" && it.value == null })
    check("rows: every catalog flag appears once", rows.map { it.name }.distinct().size == rows.size && FlagCatalog.known.all { k -> rows.any { it.name == k.name } })

    // --- su command: the script survives as ONE word through a real shell
    val tricky = RootScript("echo 'it'\\''s' \"\$HOME\" \$(echo x)\nprintf '%s\\n' \"a b\"\n")
    val cmd = Preflight.suCommand(tricky)
    val p = ProcessBuilder("sh", "-c", cmd).redirectErrorStream(true).start()
    p.outputStream.close()
    val out = p.inputStream.bufferedReader().readText(); p.waitFor()
    val expect = ProcessBuilder("sh", "-c", tricky.text).redirectErrorStream(true).start().let { q2 -> q2.outputStream.close(); q2.inputStream.bufferedReader().readText() }
    check("su: quoted script behaves exactly like the script", out == expect && out.contains("a b"))
    check("su: refuses NUL", runCatching { Preflight.suCommand(RootScript("a\u0000b")) }.isFailure)

    println(if (failures == 0) "ALL PASSED" else "$failures FAILED")
    if (failures != 0) System.exit(1)
}
