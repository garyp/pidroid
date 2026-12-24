# WebCrypto test vectors

`vectors.json` feeds `../../webcrypto.rs`. Hex strings throughout.

- `ecdsa_p256_sha256`, `ecdsa_p384_sha384`, `ed25519`, `rsa_pkcs1_sha256`, `rsa_pkcs1_sha512`,
  `rsa_pss_sha384_salt48`, `rsa_pss_sha256_salt32`, `aes_gcm`, `hmac`: picked from Project
  Wycheproof (C2SP/wycheproof, `testvectors_v1`, fetched 2026-12-15). Each entry names its source file.
  ECDSA entries carry the SubjectPublicKeyInfo (`spki`), the uncompressed point (`raw`) and the JWK from
  the same file group. The `ed25519` invalid case is the valid signature with one bit flipped (the
  Wycheproof invalid Ed25519 cases sit in groups with other keys).
- `ed25519_rfc8032_test1`: RFC 8032 section 7.1, TEST 1.
- `hmac_rfc4231_case2`: RFC 4231 section 4.3, test case 2 (the tags match the RFC and Node's `crypto`).
- `ecdsa_p256_sha384`, `ecdsa_p384_sha256`: generated locally with Node 22's WebCrypto (`subtle.generateKey`,
  `subtle.sign`), because Wycheproof has no P1363 file for a curve with the other curve's hash. The invalid
  case is the signature with its last bit flipped.
- `rsa_pss_sha256_signed_with_salt20`: a throwaway key and `openssl dgst` with `rsa_pss_saltlen:20`, a valid
  signature whose salt is not the digest's length.
- `ed25519_non_canonical_s`: the RFC 8032 signature with the group order added to `S`.
