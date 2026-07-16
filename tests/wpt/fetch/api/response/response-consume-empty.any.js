// META: global=window,worker
// META: title=Response consume empty bodies
//
// PIDROID TRIM: checkBodyBlob/checkBodyFormData/checkBodyFormDataError and
// their checkResponseWithNoBody("blob"/"formData"...) invocations below were
// removed -- Blob and FormData are Phase 2C, out of scope for the guest
// fetch surface under test. The URLSearchParams- and FormData-bodied cases
// of checkResponseWithEmptyBody were removed for the same reason (guest has
// no URLSearchParams/FormData globals). See tests/wpt/README.md.

function checkBodyText(test, response) {
  return response.text().then(function(bodyAsText) {
    assert_equals(bodyAsText, "", "Resolved value should be empty");
    assert_false(response.bodyUsed);
  });
}

function checkBodyArrayBuffer(test, response) {
  return response.arrayBuffer().then(function(bodyAsArrayBuffer) {
    assert_equals(bodyAsArrayBuffer.byteLength, 0, "Resolved value should be empty");
    assert_false(response.bodyUsed);
  });
}

function checkBodyJSON(test, response) {
  return response.json().then(
    function(bodyAsJSON) {
      assert_unreached("JSON parsing should fail");
    },
    function() {
      assert_false(response.bodyUsed);
    });
}

function checkResponseWithNoBody(bodyType, checkFunction, headers = []) {
  promise_test(function(test) {
    var response = new Response(undefined, { "headers": headers });
    assert_false(response.bodyUsed);
    return checkFunction(test, response);
  }, "Consume response's body as " + bodyType);
}

checkResponseWithNoBody("text", checkBodyText);
checkResponseWithNoBody("arrayBuffer", checkBodyArrayBuffer);
checkResponseWithNoBody("json (error case)", checkBodyJSON);

function checkResponseWithEmptyBody(bodyType, body, asText) {
  promise_test(function(test) {
    var response = new Response(body);
    assert_false(response.bodyUsed, "bodyUsed is false at init");
    if (asText) {
      return response.text().then(function(bodyAsString) {
        assert_equals(bodyAsString.length, 0, "Resolved value should be empty");
        assert_true(response.bodyUsed, "bodyUsed is true after being consumed");
      });
    }
    return response.arrayBuffer().then(function(bodyAsArrayBuffer) {
      assert_equals(bodyAsArrayBuffer.byteLength, 0, "Resolved value should be empty");
      assert_true(response.bodyUsed, "bodyUsed is true after being consumed");
    });
  }, "Consume empty " + bodyType + " response body as " + (asText ? "text" : "arrayBuffer"));
}

checkResponseWithEmptyBody("text", "", false);
checkResponseWithEmptyBody("text", "", true);
checkResponseWithEmptyBody("ArrayBuffer", new ArrayBuffer(), true);
