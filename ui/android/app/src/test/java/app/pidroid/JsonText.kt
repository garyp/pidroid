package app.pidroid

/**
 * A strict JSON reader for plain JVM tests that read the repository's JSON files (`org.json` is a
 * stub on the plain test classpath, 6a P22). Objects are `Map<String, Any?>` in file order,
 * arrays `List<Any?>`, numbers `Long` when whole, else `Double`.
 */
object JsonText {
    fun parse(text: String): Any? {
        val r = Reader(text)
        val v = r.value()
        r.space()
        require(r.at == text.length) { "trailing text at ${r.at}" }
        return v
    }

    private class Reader(val s: String) {
        var at = 0

        fun space() {
            while (at < s.length && s[at] in " \t\r\n") at++
        }

        fun expect(c: Char) {
            space()
            require(at < s.length && s[at] == c) { "expected '$c' at $at" }
            at++
        }

        fun value(): Any? {
            space()
            require(at < s.length) { "unexpected end" }
            return when (val c = s[at]) {
                '{' -> obj()
                '[' -> arr()
                '"' -> str()
                't' -> word("true", true)
                'f' -> word("false", false)
                'n' -> word("null", null)
                else -> if (c == '-' || c.isDigit()) num() else throw IllegalArgumentException("unexpected '$c' at $at")
            }
        }

        private fun word(w: String, v: Any?): Any? {
            require(s.startsWith(w, at)) { "expected $w at $at" }
            at += w.length
            return v
        }

        private fun obj(): Map<String, Any?> {
            expect('{')
            val out = LinkedHashMap<String, Any?>()
            space()
            if (s[at] == '}') return out.also { at++ }
            while (true) {
                space()
                val k = str()
                expect(':')
                out[k] = value()
                space()
                if (s[at] == '}') return out.also { at++ }
                expect(',')
            }
        }

        private fun arr(): List<Any?> {
            expect('[')
            val out = ArrayList<Any?>()
            space()
            if (s[at] == ']') return out.also { at++ }
            while (true) {
                out += value()
                space()
                if (s[at] == ']') return out.also { at++ }
                expect(',')
            }
        }

        private fun str(): String {
            require(s[at] == '"') { "expected a string at $at" }
            at++
            val out = StringBuilder()
            while (true) {
                val c = s[at++]
                when (c) {
                    '"' -> return out.toString()
                    '\\' -> when (val e = s[at++]) {
                        'u' -> out.append(s.substring(at, at + 4).toInt(16).toChar()).also { at += 4 }
                        'n' -> out.append('\n')
                        't' -> out.append('\t')
                        'r' -> out.append('\r')
                        'b' -> out.append('\b')
                        'f' -> out.append('\u000c')
                        '"', '\\', '/' -> out.append(e)
                        else -> throw IllegalArgumentException("bad escape \\$e at $at")
                    }
                    else -> out.append(c)
                }
            }
        }

        private fun num(): Number {
            val start = at
            while (at < s.length && (s[at].isDigit() || s[at] in "+-.eE")) at++
            val t = s.substring(start, at)
            return t.toLongOrNull() ?: t.toDouble()
        }
    }
}
