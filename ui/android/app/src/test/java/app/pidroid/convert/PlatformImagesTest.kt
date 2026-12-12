package app.pidroid.convert

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Which inputs go to the platform's media service: the `ftyp` sniff (pidroid-convert-wire `heif_type`). */
class PlatformImagesTest {
    private fun boxed(brand: String) = byteArrayOf(0, 0, 0, 0x18) + "ftyp$brand".toByteArray(Charsets.ISO_8859_1) + ByteArray(8)

    @Test
    fun heifAndAvifBrands() {
        for (b in listOf("heic", "heix", "mif1", "msf1", "avif", "avis")) assertTrue(b, PlatformImages.isHeifOrAvif(boxed(b)))
    }

    @Test
    fun othersStayWithTheConverter() {
        assertFalse(PlatformImages.isHeifOrAvif(boxed("isom"))) // an MP4 video
        assertFalse(PlatformImages.isHeifOrAvif(byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte())))
        assertFalse(PlatformImages.isHeifOrAvif("\u0089PNG\r\n\u001a\n\u0000\u0000\u0000\rIHDR".toByteArray(Charsets.ISO_8859_1)))
        assertFalse(PlatformImages.isHeifOrAvif(ByteArray(0)))
        assertFalse(PlatformImages.isHeifOrAvif(boxed("hei"))) // a brand of three letters and a zero
    }
}
