package org.oneios.companion.core

/** A small strict JSON reader (objects, arrays, strings, whole numbers as Long, others as Double) and a string writer. */
object Json {
    fun parse(text: String): Any? {
        val p = Reader(text)
        val v = p.value(0)
        p.space()
        if (p.i != text.length) p.fail("text after the value")
        return v
    }

    fun obj(text: String): Map<*, *>? = runCatching { parse(text) as? Map<*, *> }.getOrNull()

    fun quote(s: String): String = buildString {
        append('"')
        for (c in s) when {
            c == '"' || c == '\\' -> append('\\').append(c)
            c < ' ' -> append("\\u%04x".format(c.code))
            else -> append(c)
        }
        append('"')
    }

    private class Reader(val s: String) {
        var i = 0

        fun fail(what: String): Nothing = throw IllegalArgumentException("JSON: $what at $i")
        fun space() { while (i < s.length && s[i] in " \t\r\n") i++ }
        private fun peek(): Char { space(); return if (i < s.length) s[i] else fail("unexpected end") }
        private fun take(c: Char) { if (peek() != c) fail("expected '$c'"); i++ }

        fun value(depth: Int): Any? {
            if (depth > 32) fail("nested too deep")
            return when (val c = peek()) {
                '{' -> members(depth)
                '[' -> items(depth)
                '"' -> string()
                't' -> word("true", true)
                'f' -> word("false", false)
                'n' -> word("null", null)
                else -> if (c == '-' || c in '0'..'9') number() else fail("unexpected '$c'")
            }
        }

        private fun word(w: String, v: Any?): Any? { if (!s.startsWith(w, i)) fail("unexpected text"); i += w.length; return v }

        private fun number(): Any {
            val from = i
            while (i < s.length && (s[i] in '0'..'9' || s[i] in "+-.eE")) i++
            val t = s.substring(from, i)
            return t.toLongOrNull() ?: t.toDoubleOrNull() ?: fail("bad number")
        }

        private fun members(depth: Int): Map<String, Any?> {
            take('{')
            val m = LinkedHashMap<String, Any?>()
            if (peek() == '}') { i++; return m }
            while (true) {
                if (peek() != '"') fail("expected a name")
                val k = string()
                take(':')
                if (k in m) fail("'$k' twice")
                m[k] = value(depth + 1)
                if (peek() == ',') { i++; continue }
                take('}')
                return m
            }
        }

        private fun items(depth: Int): List<Any?> {
            take('[')
            val l = ArrayList<Any?>()
            if (peek() == ']') { i++; return l }
            while (true) {
                l += value(depth + 1)
                if (peek() == ',') { i++; continue }
                take(']')
                return l
            }
        }

        private fun string(): String {
            i++
            val b = StringBuilder()
            while (true) {
                if (i >= s.length) fail("unfinished string")
                val c = s[i++]
                if (c == '"') return b.toString()
                if (c != '\\') { b.append(c); continue }
                when (val e = if (i < s.length) s[i++] else fail("unfinished string")) {
                    '"', '\\', '/' -> b.append(e)
                    'b' -> b.append('\b')
                    'f' -> b.append('\u000c')
                    'n' -> b.append('\n')
                    'r' -> b.append('\r')
                    't' -> b.append('\t')
                    'u' -> {
                        val code = s.drop(i).take(4).takeIf { it.length == 4 }?.toIntOrNull(16) ?: fail("bad escape")
                        b.append(code.toChar()); i += 4
                    }
                    else -> fail("bad escape")
                }
            }
        }
    }
}
