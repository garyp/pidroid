// META: global=window,worker
// META: title=Request structure
//
// PIDROID TRIM: "destination", "referrer", "referrerPolicy", "mode",
// "credentials", "cache", "integrity", "isReloadNavigation",
// "isHistoryNavigation", "duplex" removed from `attributes` (and their
// isReadOnly() branches) -- these are browser navigation/CORS/streaming-upload
// concepts that a host-mediated, single-buffered-response Request does not
// model; permanently out of scope, not deferred. "blob"/"formData" methods and
// the "redirect" attribute (all now implemented in Phase 2C) are restored to
// upstream. See tests/wpt/README.md.

var request = new Request("");
var methods = ["clone",
                //Request implements Body
                "arrayBuffer",
                "blob",
                "formData",
                "json",
                "text"
              ];
var attributes = ["method",
                  "url",
                  "headers",
                  "redirect",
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

    case "redirect":
      defaultValue = "follow";
      newValue = "manual";
      break;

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