// META: global=window,worker
// META: title=Request structure
//
// PIDROID TRIM: "blob"/"formData" removed from `methods` (Blob/FormData are
// Phase 2C). "destination", "referrer", "referrerPolicy", "mode",
// "credentials", "cache", "redirect", "integrity", "isReloadNavigation",
// "isHistoryNavigation", "duplex" removed from `attributes` -- these are
// browser navigation/CORS/streaming-upload concepts not implemented by the
// guest's host-mediated, single-buffered-response Request (Phase 2B). Their
// corresponding branches in isReadOnly() below were removed to match. See
// tests/wpt/README.md.

var request = new Request("");
var methods = ["clone",
                //Request implements Body
                "arrayBuffer",
                "json",
                "text"
              ];
var attributes = ["method",
                  "url",
                  "headers",
                  //Request implements Body
                  "bodyUsed"
                 ];
var internalAttributes = ["priority",
                          "internalpriority",
                          "blocking"
                         ];

function isReadOnly(request, attributeToCheck) {
  var defaultValue = undefined;
  var newValue = undefined;
  switch (attributeToCheck) {
    case "method":
      defaultValue = "GET";
      newValue = "POST";
      break;

    case "url":
      //default value is base url
      //i.e http://example.com/fetch/api/request-structure.html
      newValue = "http://url.test";
      break;

    case "headers":
      request.headers = new Headers ({"name":"value"});
      assert_false(request.headers.has("name"), "Headers attribute is read only");
      return;

    case "bodyUsed":
      defaultValue = false;
      newValue = true;
      break;

    default:
      return;
  }

  request[attributeToCheck] = newValue;
  if (defaultValue === undefined)
    assert_not_equals(request[attributeToCheck], newValue, "Attribute " + attributeToCheck + " is read only");
  else
    assert_equals(request[attributeToCheck], defaultValue,
      "Attribute " + attributeToCheck + " is read only. Default value is " + defaultValue);
}

for (var idx in methods) {
  test(function() {
    assert_true(methods[idx] in request, "request has " + methods[idx] + " method");
  }, "Request has " + methods[idx] + " method");
}

for (var idx in attributes) {
  test(function() {
    assert_true(attributes[idx] in request, "request has " + attributes[idx] + " attribute");
    isReadOnly(request, attributes[idx]);
  }, "Check " + attributes[idx] + " attribute");
}

for (var idx in internalAttributes) {
  test(function() {
    assert_false(internalAttributes[idx] in request, "request does not expose " + internalAttributes[idx] + " attribute");
  }, "Request does not expose " + internalAttributes[idx] + " attribute");
}