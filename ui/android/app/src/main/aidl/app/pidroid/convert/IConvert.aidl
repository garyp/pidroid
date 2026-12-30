// The isolated converter (plan 1d Tasks 8b and 11b): ConvertService implements it,
// ConvertClient calls it. Bytes move through pipes, never in a Parcel (the Binder transaction
// buffer is 1 MB, shared by the whole process).
package app.pidroid.convert;

interface IConvert {
    /**
     * Starts converting the `size` bytes read from `input` with op `op` (1 HTML to text, 2 image
     * prepare; `params` as pidroid-convert-wire's `Op`) and returns at once with the read end of
     * a reliable pipe (`ParcelFileDescriptor.createReliablePipe`) that receives the converter's
     * wire format, which ends in a status byte. A conversion error closes the pipe with
     * `closeWithError`; a crash shows as a dead remote (`checkError`) or a missing status byte.
     * The service kills its own process `timeoutMs` plus a margin after the call.
     */
    ParcelFileDescriptor convert(int op, in long[] params, in ParcelFileDescriptor input, int size, long timeoutMs);

    /**
     * Starts op `op` with `params` on what `input` gives up to its end and returns at once with
     * the read end of a pipe that receives the converter's wire format as it is produced. The
     * output ends in a status byte: one that ends without it is a failure or a crash. No size
     * or time limit: the caller unbinds when it has waited too long, which ends the process.
     */
    ParcelFileDescriptor stream(int op, in long[] params, in ParcelFileDescriptor input);
}
