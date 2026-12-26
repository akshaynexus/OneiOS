package org.oneios.companion.core

import java.io.File

private var failures = 0
private fun check(name: String, cond: Boolean) { if (!cond) { failures++; println("FAIL: $name") } else println("ok:   $name") }
private fun throwsIae(f: () -> Unit): Boolean = try { f(); false } catch (e: IllegalArgumentException) { true }

/** Dependency-free tests (no JUnit needed): `kotlinc core/src -include-runtime -d t.jar && java -cp t.jar org.oneios.companion.core.SelfTestKt [outdir]`.
 *  With an outdir it also writes the generated scripts so a shell can run them (see tools/shell-test.sh). */
fun main(args: Array<String>) {
    // --- switch command
    val sw = SwitchCommand.toIos().text
    check("switch: engine ikernel + takeover", sw.contains("switch \"\$V\" 1 takeover ikernel"))
    check("switch: versionCode from the OneOS app first", sw.indexOf("dumpsys package com.fahadali.oneos") in 0 until sw.indexOf("switch.log"))
    check("switch: then switch.log, then the app's own number", sw.contains("=== OneOS app switch .* versionCode") && sw.contains("V=1; SRC=companion"))
    check("switch: never refuses for a missing versionCode", !sw.contains("@@REFUSED"))
    check("switch: own versionCode is used", SwitchCommand.toIos(ownVersionCode = 77).text.contains("V=77; SRC=companion"))
    check("switch: refuses a bad own versionCode", throwsIae { SwitchCommand.toIos(ownVersionCode = 0) })
    check("switch: ok needs @@OK switch", SwitchCommand.switchStarted(ExecResult(0, "@@OK switch\n")) && !SwitchCommand.switchStarted(ExecResult(0, "nothing\n")) && !SwitchCommand.switchStarted(ExecResult(3, "@@OK switch\n@@REFUSED x\n")))
    check("return: no session", SwitchCommand.parseReturn(ExecResult(0, "@@OK return nothing\n")).first == ReturnOutcome.NO_SESSION)
    check("return: started", SwitchCommand.parseReturn(ExecResult(0, "@@OK return started\n")).first == ReturnOutcome.STARTED)
    check("return: refused", SwitchCommand.parseReturn(ExecResult(3, "@@REFUSED oneios_return.sh is not staged\n")).let { it.first == ReturnOutcome.REFUSED && it.second.contains("not staged") })
    check("return: no answer is unknown", SwitchCommand.parseReturn(ExecResult(0, "")).first == ReturnOutcome.UNKNOWN)
    check("return: runs the root script's return verb", SwitchCommand.backToOneUi().text.contains("oneios_root.sh return"))
    val st = RootStatus.parse("@@RESULT stage present\n@@RESULT runtime 0.1.93 1 bin/xnuhost 1 0\n@@RESULT image 1 27.2.1 24B156 123\n@@RESULT session none never\n@@RESULT ready 0 iKernel needs a runtime\n@@OK status\n")
    check("status: parsed", st.stage && st.runtime == "0.1.93" && st.image == "27.2.1 (24B156)" && !st.sessionOpen && st.ready == false && st.readyWhy == "iKernel needs a runtime")
    check("status: no stage", !RootStatus.parse("@@RESULT stage none\n@@OK status\n").stage)
    check("status: open session", RootStatus.parse("@@RESULT stage present\n@@RESULT session open running\n").let { it.sessionOpen && it.sessionState == "running" })
    check("status: summary reads plainly", st.summary().any { it.startsWith("Ready to switch: no") } && RootStatus.parse("").summary().first().startsWith("Set up: no"))
    val hash = "a".repeat(64)
    val inst = StageScripts.install("/data/user/0/org.oneios.companion/cache/r.sh", hash).text
    check("rootscript: install copies as root 0700 and renames", inst.contains("chown root:root") && inst.contains("chmod 0700") && inst.contains("mv -f"))
    check("rootscript: install checks the checksum before and after", inst.split(hash).size - 1 >= 3)
    check("rootscript: install refuses while a session is open", inst.contains("starting|running|returning"))
    check("rootscript: install refuses bad checksum/path", throwsIae { StageScripts.install("/x", "zz") } && throwsIae { StageScripts.install("rel/path", hash) } && throwsIae { StageScripts.install("/x'y", hash) })
    check("switch: xnu hosted", SwitchCommand.toIos(Engine.XNU, SessionMode.HOSTED).text.contains("switch \"\$V\" 1 hosted xnu"))
    check("switch: ikernel forces takeover", SwitchCommand.toIos(Engine.IKERNEL, SessionMode.HOSTED).text.contains("takeover ikernel"))

    // --- flags
    val f = FlagSet.parse("# header\ngpu=auto\n\nboot-args-add=oneios-data-wait=1200\nbadline\ndisplay=drm\r\n")
    check("flags: parse 3 keys", f.entries.keys.toList() == listOf("gpu", "boot-args-add", "display"))
    check("flags: value keeps '='", f["boot-args-add"] == "oneios-data-wait=1200")
    check("flags: CRLF trimmed", f["display"] == "drm")
    check("flags: render round trip", FlagSet.parse(f.render()).entries == f.entries)
    check("flags: rejects bad name", throwsIae { f.with("bad name", "1") })
    check("flags: rejects newline value", throwsIae { f.with("x", "a\nb") })
    val wanted = f.with("display-hz", "120").without("gpu")
    check("flags: diff", f.diff(wanted) == listOf("+ display-hz=120", "- gpu=auto"))
    val applied = ConfCommands.apply(f, wanted)
    check("flags: apply = unset then set", applied.size == 2 && applied[0].text.contains("conf unset <<'ONEIOS_EOF'\ngpu\n") && applied[1].text.contains("conf set <<'ONEIOS_EOF'\ndisplay-hz=120\n"))
    check("flags: heredoc refuses tag", throwsIae { ConfCommands.set(mapOf("x" to "ok")); Shell.heredoc("cat", listOf("ONEIOS_EOF")) })
    check("ipa support: yes", IpaQueue.parseSupport("noise\n@@RESULT ipa-support YES\n") == IpaQueue.Support.YES)
    check("ipa support: not set up", IpaQueue.parseSupport("@@RESULT ipa-support NOT_SET_UP") == IpaQueue.Support.NOT_SET_UP)
    check("ipa support: no answer is null", IpaQueue.parseSupport("su: denied\n") == null)
    check("flags: known-good has 18 keys", DeviceProfiles.S22U_KNOWN_GOOD.size == 18)
    check("flags: every known-good key is in the catalog (except none)", DeviceProfiles.S22U_KNOWN_GOOD.keys.all { it in FlagCatalog.byName })
    check("flags: engine verb", ConfCommands.engine(Engine.XNU).text.contains("conf engine <<'ONEIOS_EOF'\nxnu\nONEIOS_EOF"))

    // --- jailbreak toggle
    val jbOff = FlagSet.parse("gpu=auto\n")
    check("jailbreak: missing key is off", !Jailbreak.isOn(jbOff))
    check("jailbreak: on writes 1, off writes an explicit 0", Jailbreak.isOn(Jailbreak.set(jbOff, true)) && Jailbreak.set(Jailbreak.set(jbOff, true), false)["ikernel-jailbreak"] == "0")
    check("jailbreak: toggle touches only its key", jbOff.diff(Jailbreak.set(jbOff, true)) == listOf("+ ikernel-jailbreak=1"))
    check("jailbreak: apply is one set", ConfCommands.apply(jbOff, Jailbreak.set(jbOff, true)).let { it.size == 1 && it[0].text.contains("conf set <<'ONEIOS_EOF'\nikernel-jailbreak=1\n") })
    check("jailbreak: tweaks are not touched", !Jailbreak.set(jbOff, true).entries.containsKey("ikernel-tweaks"))
    check("jailbreak: catalog knows it, default off", FlagCatalog.byName["ikernel-jailbreak"]?.s22uValue == "0")
    check("jailbreak: status script is read only", Jailbreak.statusScript().text.let { t -> listOf("rm ", "chmod", "chown", "mkdir", "mv ", "cp ", "tee", ">").none { t.contains(it) } })
    val jbInst = Jailbreak.parseStatus("jb_dir=1 strapped=1 sileo=1 marker=0 safe_mode=0\n")
    check("jailbreak: status parsed", jbInst.present && jbInst.sileo && !jbInst.marker && !jbInst.safeMode && jbInst.summary().startsWith("Installed"))
    check("jailbreak: nothing installed", !Jailbreak.parseStatus("jb_dir=0 strapped=0 sileo=0 marker=0 safe_mode=0").present && Jailbreak.parseStatus("").summary().startsWith("Not installed"))
    check("jailbreak: dir without bootstrap is not installed", !Jailbreak.parseStatus("jb_dir=1 strapped=0 sileo=0 marker=1 safe_mode=0").present)

    // --- IPA queue
    check("ipa: safeName", IpaQueue.safeName("My App (v1.2).IPA") == "My_App__v1.2_.ipa")
    check("ipa: safeName strips path", IpaQueue.safeName("/sdcard/Download/a b.ipa") == "a_b.ipa")
    check("ipa: safeName leading dot", IpaQueue.safeName("..hidden.ipa") == "hidden.ipa")
    check("ipa: safeName empty", IpaQueue.safeName("....ipa") == "app.ipa")
    check("ipa: safeName long", IpaQueue.safeName("x".repeat(300)).length == 96)
    check("ipa: unique", IpaQueue.uniqueName("a.ipa", setOf("a.ipa", "a-2.ipa")) == "a-3.ipa")
    check("ipa: asUserName", IpaQueue.asUserName("a.ipa") == "a.user.ipa" && IpaQueue.asUserName("a.user.ipa") == "a.user.ipa")
    check("ipa: user name is a safe name", IpaQueue.safeName("a.user.ipa") == "a.user.ipa")
    check("ipa: unique keeps the user suffix", IpaQueue.uniqueName("a.user.ipa", setOf("a.user.ipa", "a-2.user.ipa")) == "a-3.user.ipa")
    check("ipa: stage accepts a user name", !throwsIae { IpaQueue.stageScript("/x", "a.user.ipa", false) })
    check("ipa: listing marks a User app", IpaListing.parse("-rw------- 1 root root 123 2026-12-18 05:28 a.user.ipa\n-rw------- 1 root root 9 2026-12-18 05:28 b.ipa").map { it.asUser } == listOf(true, false))
    val r = IpaQueue.parseResult("""{"name":"a.ipa","ok":false,"error":"bad \"x\"\n","at":1766000000}""")
    check("ipa: parse failed result", r == IpaQueue.Result("a.ipa", false, "bad \"x\"\n", 1766000000L))
    check("ipa: parse ok result", IpaQueue.parseResult("""{"name":"b.ipa","ok":true,"error":"","at":5}""")?.ok == true)
    check("ipa: parse garbage", IpaQueue.parseResult("nope") == null)
    check("ipa: stage refuses unsafe name", throwsIae { IpaQueue.stageScript("/x", "a b.ipa", false) })
    check("ipa: deliver refuses outside stage", throwsIae { IpaQueue.deliverScript("/data/other/oneios") })
    check("ipa: deliver refuses ..", throwsIae { IpaQueue.deliverScript("${Paths.STAGE}/../x") })

    // --- cache warm, profiles, stages, output
    check("warm: label refused", throwsIae { CacheWarm.backup("a b") })
    check("warm: backup refuses running session", CacheWarm.backup("t1").text.contains("control/state"))
    check("warm: no script looks for a process by command line (it would find itself)", listOf(CacheWarm.backup("t1"), CacheWarm.restore("t1"), CacheWarm.delete("t1")).none { it.text.contains("pgrep") })
    check("warm: a label cannot leave the backup folder", listOf("..", ".", "-r", "a/b", "").all { l -> throwsIae { CacheWarm.delete(l) } && throwsIae { CacheWarm.backup(l) } })
    check("warm: backup and restore check the free space", CacheWarm.backup("t1").text.contains("not enough free space") && CacheWarm.restore("t1").text.contains("not enough free space"))
    check("warm: backup records a fingerprint", CacheWarm.backup("t1").text.contains("fp > "))
    check("warm: restore checks the fingerprint unless forced", CacheWarm.restore("t1").text.contains("fingerprint.txt") && !CacheWarm.restore("t1", force = true).text.contains("@@REFUSED the caches"))
    check("warm: restore still refuses a running session when forced", CacheWarm.restore("t1", force = true).text.contains("control/state"))
    check("profile: S22U by model", DeviceProfiles.forModel("sm-s908u1").id == "s22u")
    check("profile: unknown", DeviceProfiles.forModel("SM-X").id == "generic")
    val plan = Stages.plan(warm = false, hasQueuedIpas = true)
    check("stages: first is root", Stages.next(plan)?.id == Stages.ROOT)
    check("stages: skipped warm", plan.first { it.id == Stages.WARM }.state == StageState.SKIPPED)
    val failed = Stages.update(plan, Stages.STAGE, StageState.FAILED, "x")
    check("stages: failure stops", Stages.next(failed) == null)
    val out = RootOutput.parse("hello\n@@RESULT conf tool\n@@REFUSED nope\n")
    check("output: parse", out.results["conf"] == "tool" && out.refused == "nope" && !out.ok)

    // --- emit scripts for the shell test
    args.firstOrNull()?.let { dir ->
        File(dir).mkdirs()
        File(dir, "switch.sh").writeText(SwitchCommand.toIos(ownVersionCode = 9001).text)
        File(dir, "install.sh").writeText(StageScripts.install("/tmp/ct/newroot.sh", "a".repeat(64)).text)
        File(dir, "check.sh").writeText(StageScripts.check().text)
        File(dir, "set.sh").writeText(ConfCommands.set(linkedMapOf("display" to "drm", "boot-args-add" to "a=1 b='2' \$X")).text)
        File(dir, "stage.sh").writeText(IpaQueue.stageScript("/tmp/ct/src.ipa", "app.ipa", true).text)
        File(dir, "deliver.sh").writeText(IpaQueue.deliverScript("${Paths.STAGE}/data/guest/oneios").text)
        File(dir, "backup.sh").writeText(CacheWarm.backup("t1").text)
        File(dir, "restore.sh").writeText(CacheWarm.restore("t1").text)
        File(dir, "restore-force.sh").writeText(CacheWarm.restore("t1", force = true).text)
        File(dir, "status.sh").writeText(CacheWarm.status().text)
        File(dir, "delete.sh").writeText(CacheWarm.delete("t1").text)
        File(dir, "guest.sh").writeText(IpaQueue.guestDirScript().text)
    }
    // --- the boot page
    val old = listOf("=== OneOS switch attempt 1.1 ===", "=== [5/5] 10:00:00 Session running ===", "=== ONEIOS SESSION LAUNCHED ===")
    fun read(vararg more: String) = (old + more).fold(BootSteps.Log()) { l, x -> BootSteps.accept(l, "2.7", x) }
    check("boot: an earlier switch's lines are ignored", read() == BootSteps.Log())
    check("boot: before root accepts, the checks run", BootSteps.marks(false, read())[BootSteps.Step.CHECK] == BootSteps.Mark.RUNNING)
    val mine = "=== OneOS switch attempt 2.7 ==="
    check("boot: accepted, no stage yet -> preparing", BootSteps.marks(true, read(mine))[BootSteps.Step.PREPARE] == BootSteps.Mark.RUNNING)
    val three = read(mine, "=== [1/5] 10:14:32 Session folder and baseline ===", "=== [3/5] 10:14:33 Stopping the One UI framework ===")
    check("boot: stage 3 closes One UI", three.stage == 3 && BootSteps.marks(true, three).let { it[BootSteps.Step.WAY_BACK] == BootSteps.Mark.DONE && it[BootSteps.Step.CLOSE_ONE_UI] == BootSteps.Mark.RUNNING })
    val refused = read(mine, "PREFLIGHT REFUSED: battery too low", "=== [1/5] 10:14:32 Session folder and baseline ===")
    check("boot: a refusal is kept and fails its step", refused.failure == "battery too low" && BootSteps.marks(true, refused)[BootSteps.Step.PREPARE] == BootSteps.Mark.FAILED)
    check("boot: launched", read(mine, "=== ONEIOS SESSION LAUNCHED ===").launched)
    check("boot: the attempt is read from root's answer", BootSteps.attempt(ExecResult(0, "@@RESULT switch-attempt 1798226564.30014 1977000\n@@OK switch\n")) == ("1798226564.30014" to 1977000L))
    check("boot: no attempt line -> none", BootSteps.attempt(ExecResult(0, "@@OK switch\n")) == null)
    check("boot: the log is followed from the byte after the offset", BootSteps.follow(9).text.contains("tail -c +10 -f"))
    check("ipa: the guest folder lies inside the stage", IpaQueue.deliverScript(Paths.GUEST_ONEIOS).text.contains("${Paths.GUEST_ONEIOS}/ipa-inbox"))
    println(if (failures == 0) "ALL PASSED" else "$failures FAILED")
    if (failures != 0) System.exit(1)
}
