// The isolated HTML converter (plan 1d Task 8b): HtmlTextService implements it, HtmlTextClient
// calls it. Bytes move through pipes, never in a Parcel (the Binder transaction buffer is 1 MB,
// shared by the whole process).
package app.pidroid.html;

interface IHtmlText {
    /**
     * Starts converting the HTML read from `html` (until EOF) and returns at once with the read
     * end of a reliable pipe (`ParcelFileDescriptor.createReliablePipe`) that receives the
     * converter's wire format: the text, at most `maxOut` bytes, then 0xFF if it was cut. A
     * conversion error closes the pipe with `closeWithError`; a crash shows as a dead remote
     * (`checkError`). The service kills its own process `timeoutMs` plus a margin after the call.
     */
    ParcelFileDescriptor convert(in ParcelFileDescriptor html, int maxOut, long timeoutMs);
}
