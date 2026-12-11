package app.pidroid.device.calendar

/**
 * Writes the JSON-shaped values [JsCalendarMapper] returns as compact JSON text: keys sorted by
 * code point (the order of UTF-8 bytes, as serde_json writes a map), strings escaped as
 * serde_json escapes them (`"`, `\`, control characters; `/` and U+2028 stay as they are), a
 * lone surrogate escaped so the text stays valid UTF-8. No trailing newline. This is the text of
 * the golden `mapped.json` (P18, H17); `org.json` is not available in JVM tests (6a P22).
 *
 * It is not the reply's serializer: the handler sends `JSONObject`, whose text differs (it
 * writes `/` as `\/`, U+2028 as `\u2028` (the escape), keys unsorted). A size limit on the reply counts that
 * text, not this one (preflight H14).
 */
object JsonOut {
    fun write(value: Any?): String = StringBuilder().also { append(it, value) }.toString()

    private fun append(out: StringBuilder, value: Any?) {
        when (value) {
            null -> out.append("null")
            is String -> string(out, value)
            is Boolean -> out.append(value)
            is Long, is Int, is Short, is Byte -> out.append(value)
            is Double, is Float -> {
                val d = (value as Number).toDouble()
                require(d.isFinite()) { "JSON has no $d" }
                out.append(d)
            }
            is Map<*, *> -> {
                out.append('{')
                val keys = value.keys.map { require(it is String) { "JSON object keys are strings" }; it }
                keys.sortedWith(::compareCodePoints).forEachIndexed { i, key ->
                    if (i > 0) out.append(',')
                    string(out, key)
                    out.append(':')
                    append(out, value[key])
                }
                out.append('}')
            }
            is List<*> -> {
                out.append('[')
                value.forEachIndexed { i, item ->
                    if (i > 0) out.append(',')
                    append(out, item)
                }
                out.append(']')
            }
            else -> throw IllegalArgumentException("not a JSON value: ${value::class.java.name}")
        }
    }

    private fun string(out: StringBuilder, s: String) {
        out.append('"')
        var i = 0
        while (i < s.length) {
            val c = s[i]
            when {
                c == '"' -> out.append("\\\"")
                c == '\\' -> out.append("\\\\")
                c == '\n' -> out.append("\\n")
                c == '\r' -> out.append("\\r")
                c == '\t' -> out.append("\\t")
                c == '\b' -> out.append("\\b")
                c == '\u000c' -> out.append("\\f")
                c < ' ' -> unicode(out, c)
                c.isHighSurrogate() && i + 1 < s.length && s[i + 1].isLowSurrogate() -> {
                    out.append(c).append(s[i + 1])
                    i++
                }
                c.isSurrogate() -> unicode(out, c)
                else -> out.append(c)
            }
            i++
        }
        out.append('"')
    }

    private fun unicode(out: StringBuilder, c: Char) {
        out.append("\\u").append(c.code.toString(16).padStart(4, '0'))
    }

    private fun compareCodePoints(a: String, b: String): Int {
        var i = 0
        var j = 0
        while (i < a.length && j < b.length) {
            val x = a.codePointAt(i)
            val y = b.codePointAt(j)
            if (x != y) return x.compareTo(y)
            i += Character.charCount(x)
            j += Character.charCount(y)
        }
        return (a.length - i).compareTo(b.length - j)
    }
}
