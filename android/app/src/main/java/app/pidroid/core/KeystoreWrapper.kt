package app.pidroid.core

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.util.Log
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.ProviderException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** The Keystore key [alias] does not exist (credentials cleared, or data from another device). */
class KeystoreAliasMissingException(alias: String) :
    GeneralSecurityException("Keystore key $alias is missing; the data key cannot be unwrapped")

/** The Keystore failed while using key [alias]. */
class KeystoreFailureException(alias: String, cause: Throwable) :
    GeneralSecurityException("Keystore failure with key $alias: $cause", cause)

/**
 * Wraps the data key with an AES-256-GCM Keystore key (wrapper kind 1). Wrapped layout: the
 * 12-byte IV, then the ciphertext and 16-byte tag. The key asks for StrongBox and falls back to
 * the TEE. No user authentication and not `unlockedDeviceRequired`: background wakes must open
 * secrets.
 */
object KeystoreWrapper {
    private const val PROVIDER = "AndroidKeyStore"
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val IV_LEN = 12
    private const val TAG_BITS = 128

    fun wrap(alias: String, plain: ByteArray): ByteArray = keystore(alias) {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key(alias) ?: create(alias))
        val iv = cipher.iv
        check(iv.size == IV_LEN) { "Keystore IV is ${iv.size} bytes, not $IV_LEN" }
        iv + cipher.doFinal(plain)
    }

    fun unwrap(alias: String, wrapped: ByteArray): ByteArray {
        val key = keystore(alias) { key(alias) } ?: throw KeystoreAliasMissingException(alias)
        require(wrapped.size > IV_LEN + TAG_BITS / 8) { "wrapped key too short" }
        return keystore(alias) {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, wrapped, 0, IV_LEN))
            cipher.doFinal(wrapped, IV_LEN, wrapped.size - IV_LEN)
        }
    }

    /** Runs [f], reporting a Keystore or cipher failure as [KeystoreFailureException]. */
    private inline fun <T> keystore(alias: String, f: () -> T): T = try {
        f()
    } catch (e: GeneralSecurityException) {
        throw KeystoreFailureException(alias, e)
    } catch (e: ProviderException) {
        throw KeystoreFailureException(alias, e)
    }

    private fun key(alias: String): SecretKey? {
        val ks = KeyStore.getInstance(PROVIDER).apply { load(null) }
        return ks.getKey(alias, null) as SecretKey?
    }

    private fun create(alias: String): SecretKey {
        fun generate(strongBox: Boolean): SecretKey {
            val spec = KeyGenParameterSpec.Builder(
                alias,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setIsStrongBoxBacked(strongBox)
                .build()
            return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER)
                .apply { init(spec) }
                .generateKey()
        }
        // Logged once per key, for the owner's StrongBox check (android/README.md).
        return try {
            generate(strongBox = true).also { Log.i("Pidroid", "keystore: created $alias in StrongBox") }
        } catch (e: StrongBoxUnavailableException) {
            generate(strongBox = false).also { Log.i("Pidroid", "keystore: created $alias without StrongBox (TEE)") }
        }
    }
}
