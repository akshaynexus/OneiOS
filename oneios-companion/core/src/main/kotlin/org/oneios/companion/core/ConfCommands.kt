package org.oneios.companion.core

/** Calls of OneOS's root `conf` verb (stdin carries NAME=VALUE lines, names, or the engine word). Never run during an iOS session. */
object ConfCommands {
    private fun verb(op: String, stdin: List<String>? ): RootScript {
        val base = "sh ${Paths.ROOT_SCRIPT} conf $op"
        val body = if (stdin == null) base + "\n" else Shell.heredoc(base, stdin)
        return RootScript("cd ${Paths.STAGE} || exit 2\n$body")
    }

    /** The config file as it is (plain text); empty when no setting was ever changed, exit 3 with no OneiOS at all. Read only. */
    fun readFile(): RootScript = RootScript("[ -d ${Paths.STAGE} ] || exit 3\ncat ${Paths.STAGE}/${Paths.CONF} 2>/dev/null || true\n")

    /** The runtime's catalog and the file through its own tool (`@@RESULT catalog ...`, `@@RESULT show ...`). Read only. */
    fun load(): RootScript = verb("load", null)

    fun set(changes: Map<String, String>): RootScript {
        require(changes.isNotEmpty() && changes.size <= 64) { "1..64 changes" }
        changes.forEach { (k, v) -> FlagSet.requireName(k); FlagSet.requireValue(v) }
        return verb("set", changes.map { "${it.key}=${it.value}" })
    }

    fun unset(names: List<String>): RootScript {
        require(names.isNotEmpty() && names.size <= 64) { "1..64 names" }
        names.forEach { FlagSet.requireName(it) }
        return verb("unset", names)
    }

    fun engine(e: Engine): RootScript = verb("engine", listOf(e.word))

    /** Applies the difference between the current and the wanted set with at most one `unset` and one `set`. */
    fun apply(current: FlagSet, wanted: FlagSet): List<RootScript> {
        val sets = LinkedHashMap<String, String>()
        for ((k, v) in wanted.entries) if (current[k] != v) sets[k] = v
        val unsets = current.entries.keys.filter { it !in wanted.entries }
        return buildList {
            if (unsets.isNotEmpty()) add(unset(unsets))
            if (sets.isNotEmpty()) add(set(sets))
        }
    }
}
