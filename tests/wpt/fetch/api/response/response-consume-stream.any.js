// META: global=window,worker
// META: title=Response consume
// META: script=../resources/utils.js
//
// PIDROID TRIM: the byob reader variants (`mode="byob"` in the reader loop and
// the trailing "Reading with offset" test) are removed -- the guest has only a
// default (non-BYOB) reader; getReader() ignores a `{mode:"byob"}` option, so a
// byob variant would pass with the wrong semantics. The URLSearchParams stream
// read is removed (no URLSearchParams guest global). `Response.redirect("/")`
// is removed (Response.redirect is a navigation static the guest doesn't model;
// a redirect response has a null body regardless). Every other body-source
// stream read (empty text/blob, blob, text, arrayBuffer, formData) plus
// `Response.error().body === null` is vendored verbatim. See tests/wpt/README.md.

promise_test(function(test) {
    var body = "";
    var response = new Response("");
    return validateStreamFromString(response.body.getReader(), "");
}, "Read empty text response's body as readableStream");

promise_test(function(test) {
    var response = new Response(new Blob([], { "type" : "text/plain" }));
    return validateStreamFromString(response.body.getReader(), "");
}, "Read empty blob response's body as readableStream");

var formData = new FormData();
formData.append("name", "value");
var textData = JSON.stringify("This is response's body");
var blob = new Blob([textData], { "type" : "text/plain" });

promise_test(function(test) {
    var response = new Response(blob);
    return validateStreamFromString(response.body.getReader(), textData);
}, `Read blob response's body as readableStream`);

promise_test(function(test) {
    var response = new Response(textData);
    return validateStreamFromString(response.body.getReader(), textData);
}, `Read text response's body as readableStream`);

promise_test(function(test) {
    var arrayBuffer = new ArrayBuffer(textData.length);
    var int8Array = new Int8Array(arrayBuffer);
    for (var cptr = 0; cptr < textData.length; cptr++)
        int8Array[cptr] = textData.charCodeAt(cptr);

    return validateStreamFromString(new Response(arrayBuffer).body.getReader(), textData);
}, `Read array buffer response's body as readableStream`);

promise_test(function(test) {
    var response = new Response(formData);
    return validateStreamFromPartialString(response.body.getReader(),
    "Content-Disposition: form-data; name=\"name\"\r\n\r\nvalue");
}, `Read form data response's body as readableStream`);

test(function() {
    assert_equals(Response.error().body, null);
}, "Getting an error Response stream");
