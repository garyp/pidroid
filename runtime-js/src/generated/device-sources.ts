/* Generated from core/schema/device-sources.json by `npm run gen:types`. Do not edit. */
import type { Context } from "@earendil-works/chord/context";
import type { JsonObject } from "@earendil-works/pi-ai";
import { deviceRequest, type Request } from "../approvals.ts";

/**
 * The value of any device op (the result schemas under core/schema/device/).
 */
export type DeviceResult = Shown | CalendarListResult | CalendarEventsResult | CalendarEventResult;
export type DeviceNotes = (
  | {
      kind: "gone" | "hidden";
      items: string[];
      [k: string]: unknown;
    }
  | {
      kind: "invalid";
      count: number;
      [k: string]: unknown;
    }
)[];
export type RecurrenceRules = RecurrenceRule[];
/**
 * Items: RFC 8984 section 1.4.5: a date-time with no offset.
 */
export type LocalDateTimes = string[];

export interface Shown {
  shown: "activity" | "notification";
  [k: string]: unknown;
}
export interface CalendarListResult {
  calendars: JmapCalendar[];
  notAllowed: number;
  truncated: boolean;
  notes: DeviceNotes;
  [k: string]: unknown;
}
export interface JmapCalendar {
  id: string;
  name: string;
  color?: string;
  isVisible?: boolean;
  isSubscribed?: boolean;
  isDefault?: boolean;
  timeZone?: string | null;
  myRights?: CalendarRights;
  "pidroid.app:accountName"?: string;
  [k: string]: unknown;
}
/**
 * The draft's eight CalendarRights; there is no mayAdmin (P31).
 */
export interface CalendarRights {
  mayReadFreeBusy: boolean;
  mayReadItems: boolean;
  mayWriteAll: boolean;
  mayWriteOwn: boolean;
  mayUpdatePrivate: boolean;
  mayRSVP: boolean;
  mayShare: boolean;
  mayDelete: boolean;
  [k: string]: unknown;
}
export interface CalendarEventsResult {
  events: CalendarEvent[];
  truncated: boolean;
  notes: DeviceNotes;
  [k: string]: unknown;
}
export interface CalendarEvent {
  "@type": "Event";
  id?: string;
  baseEventId?: string;
  calendarIds?: IdSet;
  uid: string;
  title?: string;
  description?: string;
  /**
   * RFC 8984 section 1.4.5: a date-time with no offset.
   */
  start: string;
  /**
   * RFC 8984 section 1.4.8; null is a floating time.
   */
  timeZone?: string | null;
  /**
   * RFC 8984 section 1.4.6.
   */
  duration?: string;
  showWithoutTime?: boolean;
  /**
   * RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.
   */
  utcStart?: string;
  /**
   * RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.
   */
  utcEnd?: string;
  locations?: {
    [k: string]: Location;
  };
  recurrenceRules?: RecurrenceRules;
  excludedRecurrenceRules?: RecurrenceRules;
  "pidroid.app:seriesRecurrenceRules"?: RecurrenceRules;
  "pidroid.app:seriesExcludedRecurrenceRules"?: RecurrenceRules;
  "pidroid.app:seriesRecurrenceDates"?: LocalDateTimes;
  "pidroid.app:seriesExcludedDates"?: LocalDateTimes;
  recurrenceOverrides?: {
    [k: string]: {
      [k: string]: unknown;
    };
  };
  /**
   * RFC 8984 section 1.4.5: a date-time with no offset.
   */
  recurrenceId?: string;
  /**
   * RFC 8984 section 1.4.8; null is a floating time.
   */
  recurrenceIdTimeZone?: string | null;
  status?: "confirmed" | "cancelled" | "tentative";
  freeBusyStatus?: "free" | "busy";
  privacy?: "public" | "private" | "secret";
  color?: string;
  replyTo?: {
    [k: string]: string;
  };
  participants?: {
    [k: string]: Participant;
  };
  alerts?: {
    [k: string]: Alert;
  };
  mayInviteOthers?: boolean;
  hideAttendees?: boolean;
  [k: string]: unknown;
}
/**
 * A set of ids: each key's value is true.
 */
export interface IdSet {
  [k: string]: true;
}
/**
 * RFC 8984 section 4.2.5; the end time zone is a Location with relativeTo "end" (P35).
 */
export interface Location {
  "@type": "Location";
  name?: string;
  description?: string;
  relativeTo?: string;
  timeZone?: string;
  coordinates?: string;
  [k: string]: unknown;
}
/**
 * RFC 8984 section 4.3.3.
 */
export interface RecurrenceRule {
  "@type": "RecurrenceRule";
  frequency: "yearly" | "monthly" | "weekly" | "daily" | "hourly" | "minutely" | "secondly";
  interval?: number;
  rscale?: string;
  skip?: "omit" | "backward" | "forward";
  firstDayOfWeek?: "mo" | "tu" | "we" | "th" | "fr" | "sa" | "su";
  byDay?: {
    "@type": "NDay";
    day: "mo" | "tu" | "we" | "th" | "fr" | "sa" | "su";
    nthOfPeriod?: number;
    [k: string]: unknown;
  }[];
  byMonthDay?: number[];
  byMonth?: string[];
  byYearDay?: number[];
  byWeekNo?: number[];
  byHour?: number[];
  byMinute?: number[];
  bySecond?: number[];
  bySetPosition?: number[];
  count?: number;
  /**
   * RFC 8984 section 1.4.5: a date-time with no offset.
   */
  until?: string;
  [k: string]: unknown;
}
/**
 * RFC 8984 section 4.4.6.
 */
export interface Participant {
  "@type": "Participant";
  name?: string;
  email?: string;
  description?: string;
  sendTo?: {
    [k: string]: string;
  };
  kind?: string;
  roles: IdSet;
  participationStatus?: string;
  expectReply?: boolean;
  [k: string]: unknown;
}
/**
 * RFC 8984 section 4.5.2. An Android reminder whose method has no JSCalendar action (SMS) keeps action "display" and its method as pidroid.app:method.
 */
export interface Alert {
  "@type": "Alert";
  trigger: Trigger;
  action?: string;
  /**
   * RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.
   */
  acknowledged?: string;
  [k: string]: unknown;
}
/**
 * An OffsetTrigger, an AbsoluteTrigger, or a trigger of another @type (RFC 8984's UnknownTrigger).
 */
export interface Trigger {
  "@type": string;
  [k: string]: unknown;
}
export interface CalendarEventResult {
  event: CalendarEvent;
  [k: string]: unknown;
}

/** The arguments of `share` (`call /device/share`, op `share`); rules {"kind":"oneOf","a":"path","b":"text"}, {"kind":"together","a":"title","b":"text"}. */
export type ShareArgs = {
  /** Declared as `{"kind":"vfsFile","mounts":["/files","/workspace","/inbox"],"maxBytes":67108864}`. */
  path?: string;
  /** Declared as `{"kind":"text","maxBytes":102400,"min":1}`. */
  text?: string;
  /** Declared as `{"kind":"text","max":100,"cardTitle":true}`. */
  title?: string;
};

/** The arguments of `notify` (`call /device/notify`, op `post`); rules {"kind":"together","a":"tap","b":"conversationId"}. */
export type NotifyArgs = {
  /** Declared as `{"kind":"text","max":100,"min":1,"cardTitle":true,"required":true}`. */
  title: string;
  /** Declared as `{"kind":"text","max":1000,"required":true}`. */
  text: string;
  /** Declared as `{"kind":"conversationId"}`. */
  conversationId?: string;
  /** Declared as `{"kind":"tap"}`. */
  tap?: { taskId: string; key: string };
};

/** The arguments of `open` (`call /device/open`, op `open`). */
export type OpenArgs = {
  /** Declared as `{"kind":"uri","maxBytes":8192,"required":true}`. */
  url: string;
};

/** The arguments of `calendar.list` (`read /device/calendar`, op `list`). */
export type CalendarListArgs = {
  /** Declared as `{"kind":"bool","default":false}`. */
  askUser?: boolean;
};

/** The arguments of `calendar.events` (`read /device/calendar`, op `events`); rules {"kind":"range","from":"from","to":"to","maxDays":366}. */
export type CalendarEventsArgs = {
  /** Declared as `{"kind":"when","required":true}`. */
  from: string;
  /** Declared as `{"kind":"when","required":true}`. */
  to: string;
  /** Declared as `{"kind":"items","max":50}`. */
  calendars?: string[];
  /** Declared as `{"kind":"int","min":1,"max":200,"default":50}`. */
  limit?: number;
};

/** The arguments of `calendar.search` (`read /device/calendar`, op `search`); rules {"kind":"range","from":"from","to":"to","maxDays":366}. */
export type CalendarSearchArgs = {
  /** Declared as `{"kind":"text","min":1,"max":200,"cardSafe":true,"required":true}`. */
  query: string;
  /** Declared as `{"kind":"when"}`. */
  from?: string;
  /** Declared as `{"kind":"when"}`. */
  to?: string;
  /** Declared as `{"kind":"items","max":50}`. */
  calendars?: string[];
  /** Declared as `{"kind":"int","min":1,"max":200,"default":50}`. */
  limit?: number;
};

/** The arguments of `calendar.event` (`read /device/calendar`, op `event`). */
export type CalendarEventArgs = {
  /** Declared as `{"kind":"id","required":true}`. */
  calendarId: string;
  /** Declared as `{"kind":"id","required":true}`. */
  eventId: string;
  /** Declared as `{"kind":"when","required":true}`. */
  begin: string;
};

/** A JSON Schema with nothing left to resolve: no `$ref`, `$id`, `$schema` or `$defs`. */
export type JsonSchema = { readonly [k: string]: unknown };

/**
 * Sends one op to the host: `device_read` for `read`, `device_call` for `call` (src/pidroid/device.ts binds it to
 * an extension). Resolves with the value Rust checked against the op's result schema; rejects with a `DeviceError`.
 */
export type DeviceInvoke = (
  verb: "read" | "call",
  path: string,
  op: string,
  args: JsonObject,
  context?: Context,
) => Promise<unknown>;

/**
 * One op of a device source. Call it with the op's arguments and, inside a tool call, the call's `context`, so the
 * user's answer on that call's card covers it. It resolves with the typed value and rejects with a typed
 * `DeviceError`; it checks nothing and writes no text.
 */
export type DeviceOp<A, R> = {
  (args: A, context?: Context): Promise<R>;
  /** The op's request, for `declareCapabilities`: `{verb, path, args: {op, ...args}}`, keys sorted. */
  request(args: A): Request;
  /** The op's result schema, every `$ref` inlined. */
  readonly schema: JsonSchema;
  /** A tool's `structuredOutputSchema`: `{oneOf: [schema, {error: DeviceErrorData}]}`. */
  readonly toolSchema: JsonSchema;
  /** A list op's JSON Pointer to the result's list array (the declaration's `result.list.pointer`); else absent. */
  readonly listPointer?: string;
};

/**
 * `value` and everything in it frozen. The schemas are shared by every extension's binding, so none may change
 * what another's tool results are checked against.
 */
function deepFreeze<T>(value: T): T {
  if (value !== null && typeof value === "object" && !Object.isFrozen(value)) {
    for (const v of Object.values(value)) deepFreeze(v);
    Object.freeze(value);
  }
  return value;
}

/** `DeviceErrorData` (core/schema/device/error.json): the eight codes of a typed device error. */
export const DEVICE_ERROR_SCHEMA: JsonSchema = deepFreeze({
  "title": "DeviceErrorData",
  "type": "object",
  "oneOf": [
    {
      "properties": {
        "code": {
          "const": "capability_required"
        },
        "verb": {
          "type": "string"
        },
        "path": {
          "type": "string"
        }
      },
      "required": [
        "code",
        "verb",
        "path"
      ]
    },
    {
      "properties": {
        "code": {
          "const": "capability_denied"
        },
        "verb": {
          "type": "string"
        },
        "path": {
          "type": "string"
        }
      },
      "required": [
        "code",
        "verb",
        "path"
      ]
    },
    {
      "properties": {
        "code": {
          "const": "none_allowed"
        },
        "items": {
          "type": "array",
          "items": {
            "type": "string"
          }
        }
      },
      "required": [
        "code",
        "items"
      ]
    },
    {
      "properties": {
        "code": {
          "const": "permission_off"
        },
        "source": {
          "type": "string"
        },
        "permission": {
          "type": "string"
        }
      },
      "required": [
        "code",
        "source",
        "permission"
      ]
    },
    {
      "properties": {
        "code": {
          "const": "rate_limited"
        },
        "source": {
          "type": "string"
        },
        "retryAfterMs": {
          "type": "integer",
          "minimum": 0
        }
      },
      "required": [
        "code",
        "source",
        "retryAfterMs"
      ]
    },
    {
      "properties": {
        "code": {
          "const": "invalid_args"
        },
        "arg": {
          "type": "string"
        },
        "rule": {
          "type": "string"
        }
      },
      "required": [
        "code",
        "arg",
        "rule"
      ]
    },
    {
      "properties": {
        "code": {
          "const": "unsupported"
        },
        "source": {
          "type": "string"
        }
      },
      "required": [
        "code",
        "source"
      ]
    },
    {
      "properties": {
        "code": {
          "const": "device_error"
        },
        "detail": {
          "type": "string"
        }
      },
      "required": [
        "code",
        "detail"
      ]
    }
  ]
});

/** Each result schema, every `$ref` inlined, by its type's name. */
const SCHEMAS: { readonly [type: string]: JsonSchema } = deepFreeze({
  Shown: {
    "title": "Shown",
    "type": "object",
    "properties": {
      "shown": {
        "enum": [
          "activity",
          "notification"
        ]
      }
    },
    "required": [
      "shown"
    ]
  },
  CalendarListResult: {
    "title": "CalendarListResult",
    "type": "object",
    "properties": {
      "calendars": {
        "type": "array",
        "items": {
          "title": "JmapCalendar",
          "type": "object",
          "properties": {
            "id": {
              "type": "string"
            },
            "name": {
              "type": "string"
            },
            "color": {
              "type": "string"
            },
            "isVisible": {
              "type": "boolean"
            },
            "isSubscribed": {
              "type": "boolean"
            },
            "isDefault": {
              "type": "boolean"
            },
            "timeZone": {
              "type": [
                "string",
                "null"
              ]
            },
            "myRights": {
              "description": "The draft's eight CalendarRights; there is no mayAdmin (P31).",
              "type": "object",
              "properties": {
                "mayReadFreeBusy": {
                  "type": "boolean"
                },
                "mayReadItems": {
                  "type": "boolean"
                },
                "mayWriteAll": {
                  "type": "boolean"
                },
                "mayWriteOwn": {
                  "type": "boolean"
                },
                "mayUpdatePrivate": {
                  "type": "boolean"
                },
                "mayRSVP": {
                  "type": "boolean"
                },
                "mayShare": {
                  "type": "boolean"
                },
                "mayDelete": {
                  "type": "boolean"
                }
              },
              "required": [
                "mayReadFreeBusy",
                "mayReadItems",
                "mayWriteAll",
                "mayWriteOwn",
                "mayUpdatePrivate",
                "mayRSVP",
                "mayShare",
                "mayDelete"
              ]
            },
            "pidroid.app:accountName": {
              "type": "string"
            }
          },
          "required": [
            "id",
            "name"
          ]
        }
      },
      "notAllowed": {
        "type": "integer",
        "minimum": 0
      },
      "truncated": {
        "type": "boolean"
      },
      "notes": {
        "title": "DeviceNotes",
        "type": "array",
        "items": {
          "oneOf": [
            {
              "type": "object",
              "properties": {
                "kind": {
                  "enum": [
                    "gone",
                    "hidden"
                  ]
                },
                "items": {
                  "type": "array",
                  "items": {
                    "type": "string"
                  }
                }
              },
              "required": [
                "kind",
                "items"
              ]
            },
            {
              "type": "object",
              "properties": {
                "kind": {
                  "const": "invalid"
                },
                "count": {
                  "type": "integer",
                  "minimum": 0
                }
              },
              "required": [
                "kind",
                "count"
              ]
            }
          ]
        }
      }
    },
    "required": [
      "calendars",
      "notAllowed",
      "truncated",
      "notes"
    ]
  },
  CalendarEventsResult: {
    "title": "CalendarEventsResult",
    "type": "object",
    "properties": {
      "events": {
        "type": "array",
        "items": {
          "title": "CalendarEvent",
          "type": "object",
          "properties": {
            "@type": {
              "const": "Event"
            },
            "id": {
              "type": "string"
            },
            "baseEventId": {
              "type": "string"
            },
            "calendarIds": {
              "description": "A set of ids: each key's value is true.",
              "type": "object",
              "additionalProperties": {
                "const": true
              }
            },
            "uid": {
              "type": "string"
            },
            "title": {
              "type": "string"
            },
            "description": {
              "type": "string"
            },
            "start": {
              "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
              "type": "string",
              "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
            },
            "timeZone": {
              "description": "RFC 8984 section 1.4.8; null is a floating time.",
              "type": [
                "string",
                "null"
              ]
            },
            "duration": {
              "description": "RFC 8984 section 1.4.6.",
              "type": "string",
              "pattern": "^P(([0-9]+W([0-9]+D)?|[0-9]+D)(T([0-9]+H([0-9]+M([0-9]+(\\.[0-9]+)?S)?)?|[0-9]+M([0-9]+(\\.[0-9]+)?S)?|[0-9]+(\\.[0-9]+)?S))?|T([0-9]+H([0-9]+M([0-9]+(\\.[0-9]+)?S)?)?|[0-9]+M([0-9]+(\\.[0-9]+)?S)?|[0-9]+(\\.[0-9]+)?S))$"
            },
            "showWithoutTime": {
              "type": "boolean"
            },
            "utcStart": {
              "description": "RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.",
              "type": "string",
              "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?Z$"
            },
            "utcEnd": {
              "description": "RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.",
              "type": "string",
              "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?Z$"
            },
            "locations": {
              "type": "object",
              "additionalProperties": {
                "description": "RFC 8984 section 4.2.5; the end time zone is a Location with relativeTo \"end\" (P35).",
                "type": "object",
                "properties": {
                  "@type": {
                    "const": "Location"
                  },
                  "name": {
                    "type": "string"
                  },
                  "description": {
                    "type": "string"
                  },
                  "relativeTo": {
                    "type": "string"
                  },
                  "timeZone": {
                    "type": "string"
                  },
                  "coordinates": {
                    "type": "string"
                  }
                },
                "required": [
                  "@type"
                ]
              }
            },
            "recurrenceRules": {
              "type": "array",
              "items": {
                "description": "RFC 8984 section 4.3.3.",
                "type": "object",
                "properties": {
                  "@type": {
                    "const": "RecurrenceRule"
                  },
                  "frequency": {
                    "enum": [
                      "yearly",
                      "monthly",
                      "weekly",
                      "daily",
                      "hourly",
                      "minutely",
                      "secondly"
                    ]
                  },
                  "interval": {
                    "type": "integer",
                    "minimum": 1
                  },
                  "rscale": {
                    "type": "string"
                  },
                  "skip": {
                    "enum": [
                      "omit",
                      "backward",
                      "forward"
                    ]
                  },
                  "firstDayOfWeek": {
                    "enum": [
                      "mo",
                      "tu",
                      "we",
                      "th",
                      "fr",
                      "sa",
                      "su"
                    ]
                  },
                  "byDay": {
                    "type": "array",
                    "items": {
                      "type": "object",
                      "properties": {
                        "@type": {
                          "const": "NDay"
                        },
                        "day": {
                          "enum": [
                            "mo",
                            "tu",
                            "we",
                            "th",
                            "fr",
                            "sa",
                            "su"
                          ]
                        },
                        "nthOfPeriod": {
                          "type": "integer"
                        }
                      },
                      "required": [
                        "@type",
                        "day"
                      ]
                    }
                  },
                  "byMonthDay": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byMonth": {
                    "type": "array",
                    "items": {
                      "type": "string"
                    }
                  },
                  "byYearDay": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byWeekNo": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byHour": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byMinute": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "bySecond": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "bySetPosition": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "count": {
                    "type": "integer",
                    "minimum": 0
                  },
                  "until": {
                    "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                    "type": "string",
                    "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
                  }
                },
                "required": [
                  "@type",
                  "frequency"
                ]
              }
            },
            "excludedRecurrenceRules": {
              "type": "array",
              "items": {
                "description": "RFC 8984 section 4.3.3.",
                "type": "object",
                "properties": {
                  "@type": {
                    "const": "RecurrenceRule"
                  },
                  "frequency": {
                    "enum": [
                      "yearly",
                      "monthly",
                      "weekly",
                      "daily",
                      "hourly",
                      "minutely",
                      "secondly"
                    ]
                  },
                  "interval": {
                    "type": "integer",
                    "minimum": 1
                  },
                  "rscale": {
                    "type": "string"
                  },
                  "skip": {
                    "enum": [
                      "omit",
                      "backward",
                      "forward"
                    ]
                  },
                  "firstDayOfWeek": {
                    "enum": [
                      "mo",
                      "tu",
                      "we",
                      "th",
                      "fr",
                      "sa",
                      "su"
                    ]
                  },
                  "byDay": {
                    "type": "array",
                    "items": {
                      "type": "object",
                      "properties": {
                        "@type": {
                          "const": "NDay"
                        },
                        "day": {
                          "enum": [
                            "mo",
                            "tu",
                            "we",
                            "th",
                            "fr",
                            "sa",
                            "su"
                          ]
                        },
                        "nthOfPeriod": {
                          "type": "integer"
                        }
                      },
                      "required": [
                        "@type",
                        "day"
                      ]
                    }
                  },
                  "byMonthDay": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byMonth": {
                    "type": "array",
                    "items": {
                      "type": "string"
                    }
                  },
                  "byYearDay": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byWeekNo": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byHour": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byMinute": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "bySecond": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "bySetPosition": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "count": {
                    "type": "integer",
                    "minimum": 0
                  },
                  "until": {
                    "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                    "type": "string",
                    "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
                  }
                },
                "required": [
                  "@type",
                  "frequency"
                ]
              }
            },
            "pidroid.app:seriesRecurrenceRules": {
              "type": "array",
              "items": {
                "description": "RFC 8984 section 4.3.3.",
                "type": "object",
                "properties": {
                  "@type": {
                    "const": "RecurrenceRule"
                  },
                  "frequency": {
                    "enum": [
                      "yearly",
                      "monthly",
                      "weekly",
                      "daily",
                      "hourly",
                      "minutely",
                      "secondly"
                    ]
                  },
                  "interval": {
                    "type": "integer",
                    "minimum": 1
                  },
                  "rscale": {
                    "type": "string"
                  },
                  "skip": {
                    "enum": [
                      "omit",
                      "backward",
                      "forward"
                    ]
                  },
                  "firstDayOfWeek": {
                    "enum": [
                      "mo",
                      "tu",
                      "we",
                      "th",
                      "fr",
                      "sa",
                      "su"
                    ]
                  },
                  "byDay": {
                    "type": "array",
                    "items": {
                      "type": "object",
                      "properties": {
                        "@type": {
                          "const": "NDay"
                        },
                        "day": {
                          "enum": [
                            "mo",
                            "tu",
                            "we",
                            "th",
                            "fr",
                            "sa",
                            "su"
                          ]
                        },
                        "nthOfPeriod": {
                          "type": "integer"
                        }
                      },
                      "required": [
                        "@type",
                        "day"
                      ]
                    }
                  },
                  "byMonthDay": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byMonth": {
                    "type": "array",
                    "items": {
                      "type": "string"
                    }
                  },
                  "byYearDay": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byWeekNo": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byHour": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byMinute": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "bySecond": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "bySetPosition": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "count": {
                    "type": "integer",
                    "minimum": 0
                  },
                  "until": {
                    "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                    "type": "string",
                    "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
                  }
                },
                "required": [
                  "@type",
                  "frequency"
                ]
              }
            },
            "pidroid.app:seriesExcludedRecurrenceRules": {
              "type": "array",
              "items": {
                "description": "RFC 8984 section 4.3.3.",
                "type": "object",
                "properties": {
                  "@type": {
                    "const": "RecurrenceRule"
                  },
                  "frequency": {
                    "enum": [
                      "yearly",
                      "monthly",
                      "weekly",
                      "daily",
                      "hourly",
                      "minutely",
                      "secondly"
                    ]
                  },
                  "interval": {
                    "type": "integer",
                    "minimum": 1
                  },
                  "rscale": {
                    "type": "string"
                  },
                  "skip": {
                    "enum": [
                      "omit",
                      "backward",
                      "forward"
                    ]
                  },
                  "firstDayOfWeek": {
                    "enum": [
                      "mo",
                      "tu",
                      "we",
                      "th",
                      "fr",
                      "sa",
                      "su"
                    ]
                  },
                  "byDay": {
                    "type": "array",
                    "items": {
                      "type": "object",
                      "properties": {
                        "@type": {
                          "const": "NDay"
                        },
                        "day": {
                          "enum": [
                            "mo",
                            "tu",
                            "we",
                            "th",
                            "fr",
                            "sa",
                            "su"
                          ]
                        },
                        "nthOfPeriod": {
                          "type": "integer"
                        }
                      },
                      "required": [
                        "@type",
                        "day"
                      ]
                    }
                  },
                  "byMonthDay": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byMonth": {
                    "type": "array",
                    "items": {
                      "type": "string"
                    }
                  },
                  "byYearDay": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byWeekNo": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byHour": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "byMinute": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "bySecond": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "bySetPosition": {
                    "type": "array",
                    "items": {
                      "type": "integer"
                    }
                  },
                  "count": {
                    "type": "integer",
                    "minimum": 0
                  },
                  "until": {
                    "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                    "type": "string",
                    "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
                  }
                },
                "required": [
                  "@type",
                  "frequency"
                ]
              }
            },
            "pidroid.app:seriesRecurrenceDates": {
              "type": "array",
              "items": {
                "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                "type": "string",
                "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
              }
            },
            "pidroid.app:seriesExcludedDates": {
              "type": "array",
              "items": {
                "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                "type": "string",
                "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
              }
            },
            "recurrenceOverrides": {
              "type": "object",
              "propertyNames": {
                "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                "type": "string",
                "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
              },
              "additionalProperties": {
                "type": "object"
              }
            },
            "recurrenceId": {
              "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
              "type": "string",
              "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
            },
            "recurrenceIdTimeZone": {
              "description": "RFC 8984 section 1.4.8; null is a floating time.",
              "type": [
                "string",
                "null"
              ]
            },
            "status": {
              "enum": [
                "confirmed",
                "cancelled",
                "tentative"
              ]
            },
            "freeBusyStatus": {
              "enum": [
                "free",
                "busy"
              ]
            },
            "privacy": {
              "enum": [
                "public",
                "private",
                "secret"
              ]
            },
            "color": {
              "type": "string"
            },
            "replyTo": {
              "type": "object",
              "additionalProperties": {
                "type": "string"
              }
            },
            "participants": {
              "type": "object",
              "additionalProperties": {
                "description": "RFC 8984 section 4.4.6.",
                "type": "object",
                "properties": {
                  "@type": {
                    "const": "Participant"
                  },
                  "name": {
                    "type": "string"
                  },
                  "email": {
                    "type": "string"
                  },
                  "description": {
                    "type": "string"
                  },
                  "sendTo": {
                    "type": "object",
                    "additionalProperties": {
                      "type": "string"
                    }
                  },
                  "kind": {
                    "type": "string"
                  },
                  "roles": {
                    "description": "A set of ids: each key's value is true.",
                    "type": "object",
                    "additionalProperties": {
                      "const": true
                    }
                  },
                  "participationStatus": {
                    "type": "string"
                  },
                  "expectReply": {
                    "type": "boolean"
                  }
                },
                "required": [
                  "@type",
                  "roles"
                ]
              }
            },
            "alerts": {
              "type": "object",
              "additionalProperties": {
                "description": "RFC 8984 section 4.5.2. An Android reminder whose method has no JSCalendar action (SMS) keeps action \"display\" and its method as pidroid.app:method.",
                "type": "object",
                "properties": {
                  "@type": {
                    "const": "Alert"
                  },
                  "trigger": {
                    "description": "An OffsetTrigger, an AbsoluteTrigger, or a trigger of another @type (RFC 8984's UnknownTrigger).",
                    "type": "object",
                    "properties": {
                      "@type": {
                        "type": "string"
                      }
                    },
                    "required": [
                      "@type"
                    ],
                    "if": {
                      "properties": {
                        "@type": {
                          "const": "OffsetTrigger"
                        }
                      },
                      "required": [
                        "@type"
                      ]
                    },
                    "then": {
                      "type": "object",
                      "properties": {
                        "@type": {
                          "const": "OffsetTrigger"
                        },
                        "offset": {
                          "description": "RFC 8984 section 1.4.7.",
                          "type": "string",
                          "pattern": "^[+-]?P(([0-9]+W([0-9]+D)?|[0-9]+D)(T([0-9]+H([0-9]+M([0-9]+(\\.[0-9]+)?S)?)?|[0-9]+M([0-9]+(\\.[0-9]+)?S)?|[0-9]+(\\.[0-9]+)?S))?|T([0-9]+H([0-9]+M([0-9]+(\\.[0-9]+)?S)?)?|[0-9]+M([0-9]+(\\.[0-9]+)?S)?|[0-9]+(\\.[0-9]+)?S))$"
                        },
                        "relativeTo": {
                          "enum": [
                            "start",
                            "end"
                          ]
                        }
                      },
                      "required": [
                        "@type",
                        "offset"
                      ]
                    },
                    "else": {
                      "if": {
                        "properties": {
                          "@type": {
                            "const": "AbsoluteTrigger"
                          }
                        },
                        "required": [
                          "@type"
                        ]
                      },
                      "then": {
                        "properties": {
                          "when": {
                            "description": "RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.",
                            "type": "string",
                            "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?Z$"
                          }
                        },
                        "required": [
                          "when"
                        ]
                      }
                    }
                  },
                  "action": {
                    "type": "string"
                  },
                  "acknowledged": {
                    "description": "RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.",
                    "type": "string",
                    "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?Z$"
                  }
                },
                "required": [
                  "@type",
                  "trigger"
                ]
              }
            },
            "mayInviteOthers": {
              "type": "boolean"
            },
            "hideAttendees": {
              "type": "boolean"
            }
          },
          "required": [
            "@type",
            "uid",
            "start"
          ],
          "dependentRequired": {
            "recurrenceId": [
              "recurrenceIdTimeZone"
            ],
            "recurrenceIdTimeZone": [
              "recurrenceId"
            ]
          },
          "if": {
            "required": [
              "recurrenceId"
            ]
          },
          "then": {
            "properties": {
              "recurrenceRules": false,
              "excludedRecurrenceRules": false,
              "recurrenceOverrides": false
            },
            "anyOf": [
              {
                "required": [
                  "pidroid.app:seriesRecurrenceRules"
                ]
              },
              {
                "required": [
                  "pidroid.app:seriesRecurrenceDates"
                ]
              },
              {
                "required": [
                  "pidroid.app:rrule"
                ]
              }
            ]
          }
        }
      },
      "truncated": {
        "type": "boolean"
      },
      "notes": {
        "title": "DeviceNotes",
        "type": "array",
        "items": {
          "oneOf": [
            {
              "type": "object",
              "properties": {
                "kind": {
                  "enum": [
                    "gone",
                    "hidden"
                  ]
                },
                "items": {
                  "type": "array",
                  "items": {
                    "type": "string"
                  }
                }
              },
              "required": [
                "kind",
                "items"
              ]
            },
            {
              "type": "object",
              "properties": {
                "kind": {
                  "const": "invalid"
                },
                "count": {
                  "type": "integer",
                  "minimum": 0
                }
              },
              "required": [
                "kind",
                "count"
              ]
            }
          ]
        }
      }
    },
    "required": [
      "events",
      "truncated",
      "notes"
    ]
  },
  CalendarEventResult: {
    "title": "CalendarEventResult",
    "type": "object",
    "properties": {
      "event": {
        "title": "CalendarEvent",
        "type": "object",
        "properties": {
          "@type": {
            "const": "Event"
          },
          "id": {
            "type": "string"
          },
          "baseEventId": {
            "type": "string"
          },
          "calendarIds": {
            "description": "A set of ids: each key's value is true.",
            "type": "object",
            "additionalProperties": {
              "const": true
            }
          },
          "uid": {
            "type": "string"
          },
          "title": {
            "type": "string"
          },
          "description": {
            "type": "string"
          },
          "start": {
            "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
            "type": "string",
            "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
          },
          "timeZone": {
            "description": "RFC 8984 section 1.4.8; null is a floating time.",
            "type": [
              "string",
              "null"
            ]
          },
          "duration": {
            "description": "RFC 8984 section 1.4.6.",
            "type": "string",
            "pattern": "^P(([0-9]+W([0-9]+D)?|[0-9]+D)(T([0-9]+H([0-9]+M([0-9]+(\\.[0-9]+)?S)?)?|[0-9]+M([0-9]+(\\.[0-9]+)?S)?|[0-9]+(\\.[0-9]+)?S))?|T([0-9]+H([0-9]+M([0-9]+(\\.[0-9]+)?S)?)?|[0-9]+M([0-9]+(\\.[0-9]+)?S)?|[0-9]+(\\.[0-9]+)?S))$"
          },
          "showWithoutTime": {
            "type": "boolean"
          },
          "utcStart": {
            "description": "RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.",
            "type": "string",
            "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?Z$"
          },
          "utcEnd": {
            "description": "RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.",
            "type": "string",
            "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?Z$"
          },
          "locations": {
            "type": "object",
            "additionalProperties": {
              "description": "RFC 8984 section 4.2.5; the end time zone is a Location with relativeTo \"end\" (P35).",
              "type": "object",
              "properties": {
                "@type": {
                  "const": "Location"
                },
                "name": {
                  "type": "string"
                },
                "description": {
                  "type": "string"
                },
                "relativeTo": {
                  "type": "string"
                },
                "timeZone": {
                  "type": "string"
                },
                "coordinates": {
                  "type": "string"
                }
              },
              "required": [
                "@type"
              ]
            }
          },
          "recurrenceRules": {
            "type": "array",
            "items": {
              "description": "RFC 8984 section 4.3.3.",
              "type": "object",
              "properties": {
                "@type": {
                  "const": "RecurrenceRule"
                },
                "frequency": {
                  "enum": [
                    "yearly",
                    "monthly",
                    "weekly",
                    "daily",
                    "hourly",
                    "minutely",
                    "secondly"
                  ]
                },
                "interval": {
                  "type": "integer",
                  "minimum": 1
                },
                "rscale": {
                  "type": "string"
                },
                "skip": {
                  "enum": [
                    "omit",
                    "backward",
                    "forward"
                  ]
                },
                "firstDayOfWeek": {
                  "enum": [
                    "mo",
                    "tu",
                    "we",
                    "th",
                    "fr",
                    "sa",
                    "su"
                  ]
                },
                "byDay": {
                  "type": "array",
                  "items": {
                    "type": "object",
                    "properties": {
                      "@type": {
                        "const": "NDay"
                      },
                      "day": {
                        "enum": [
                          "mo",
                          "tu",
                          "we",
                          "th",
                          "fr",
                          "sa",
                          "su"
                        ]
                      },
                      "nthOfPeriod": {
                        "type": "integer"
                      }
                    },
                    "required": [
                      "@type",
                      "day"
                    ]
                  }
                },
                "byMonthDay": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byMonth": {
                  "type": "array",
                  "items": {
                    "type": "string"
                  }
                },
                "byYearDay": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byWeekNo": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byHour": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byMinute": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "bySecond": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "bySetPosition": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "count": {
                  "type": "integer",
                  "minimum": 0
                },
                "until": {
                  "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                  "type": "string",
                  "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
                }
              },
              "required": [
                "@type",
                "frequency"
              ]
            }
          },
          "excludedRecurrenceRules": {
            "type": "array",
            "items": {
              "description": "RFC 8984 section 4.3.3.",
              "type": "object",
              "properties": {
                "@type": {
                  "const": "RecurrenceRule"
                },
                "frequency": {
                  "enum": [
                    "yearly",
                    "monthly",
                    "weekly",
                    "daily",
                    "hourly",
                    "minutely",
                    "secondly"
                  ]
                },
                "interval": {
                  "type": "integer",
                  "minimum": 1
                },
                "rscale": {
                  "type": "string"
                },
                "skip": {
                  "enum": [
                    "omit",
                    "backward",
                    "forward"
                  ]
                },
                "firstDayOfWeek": {
                  "enum": [
                    "mo",
                    "tu",
                    "we",
                    "th",
                    "fr",
                    "sa",
                    "su"
                  ]
                },
                "byDay": {
                  "type": "array",
                  "items": {
                    "type": "object",
                    "properties": {
                      "@type": {
                        "const": "NDay"
                      },
                      "day": {
                        "enum": [
                          "mo",
                          "tu",
                          "we",
                          "th",
                          "fr",
                          "sa",
                          "su"
                        ]
                      },
                      "nthOfPeriod": {
                        "type": "integer"
                      }
                    },
                    "required": [
                      "@type",
                      "day"
                    ]
                  }
                },
                "byMonthDay": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byMonth": {
                  "type": "array",
                  "items": {
                    "type": "string"
                  }
                },
                "byYearDay": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byWeekNo": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byHour": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byMinute": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "bySecond": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "bySetPosition": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "count": {
                  "type": "integer",
                  "minimum": 0
                },
                "until": {
                  "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                  "type": "string",
                  "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
                }
              },
              "required": [
                "@type",
                "frequency"
              ]
            }
          },
          "pidroid.app:seriesRecurrenceRules": {
            "type": "array",
            "items": {
              "description": "RFC 8984 section 4.3.3.",
              "type": "object",
              "properties": {
                "@type": {
                  "const": "RecurrenceRule"
                },
                "frequency": {
                  "enum": [
                    "yearly",
                    "monthly",
                    "weekly",
                    "daily",
                    "hourly",
                    "minutely",
                    "secondly"
                  ]
                },
                "interval": {
                  "type": "integer",
                  "minimum": 1
                },
                "rscale": {
                  "type": "string"
                },
                "skip": {
                  "enum": [
                    "omit",
                    "backward",
                    "forward"
                  ]
                },
                "firstDayOfWeek": {
                  "enum": [
                    "mo",
                    "tu",
                    "we",
                    "th",
                    "fr",
                    "sa",
                    "su"
                  ]
                },
                "byDay": {
                  "type": "array",
                  "items": {
                    "type": "object",
                    "properties": {
                      "@type": {
                        "const": "NDay"
                      },
                      "day": {
                        "enum": [
                          "mo",
                          "tu",
                          "we",
                          "th",
                          "fr",
                          "sa",
                          "su"
                        ]
                      },
                      "nthOfPeriod": {
                        "type": "integer"
                      }
                    },
                    "required": [
                      "@type",
                      "day"
                    ]
                  }
                },
                "byMonthDay": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byMonth": {
                  "type": "array",
                  "items": {
                    "type": "string"
                  }
                },
                "byYearDay": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byWeekNo": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byHour": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byMinute": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "bySecond": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "bySetPosition": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "count": {
                  "type": "integer",
                  "minimum": 0
                },
                "until": {
                  "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                  "type": "string",
                  "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
                }
              },
              "required": [
                "@type",
                "frequency"
              ]
            }
          },
          "pidroid.app:seriesExcludedRecurrenceRules": {
            "type": "array",
            "items": {
              "description": "RFC 8984 section 4.3.3.",
              "type": "object",
              "properties": {
                "@type": {
                  "const": "RecurrenceRule"
                },
                "frequency": {
                  "enum": [
                    "yearly",
                    "monthly",
                    "weekly",
                    "daily",
                    "hourly",
                    "minutely",
                    "secondly"
                  ]
                },
                "interval": {
                  "type": "integer",
                  "minimum": 1
                },
                "rscale": {
                  "type": "string"
                },
                "skip": {
                  "enum": [
                    "omit",
                    "backward",
                    "forward"
                  ]
                },
                "firstDayOfWeek": {
                  "enum": [
                    "mo",
                    "tu",
                    "we",
                    "th",
                    "fr",
                    "sa",
                    "su"
                  ]
                },
                "byDay": {
                  "type": "array",
                  "items": {
                    "type": "object",
                    "properties": {
                      "@type": {
                        "const": "NDay"
                      },
                      "day": {
                        "enum": [
                          "mo",
                          "tu",
                          "we",
                          "th",
                          "fr",
                          "sa",
                          "su"
                        ]
                      },
                      "nthOfPeriod": {
                        "type": "integer"
                      }
                    },
                    "required": [
                      "@type",
                      "day"
                    ]
                  }
                },
                "byMonthDay": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byMonth": {
                  "type": "array",
                  "items": {
                    "type": "string"
                  }
                },
                "byYearDay": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byWeekNo": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byHour": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "byMinute": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "bySecond": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "bySetPosition": {
                  "type": "array",
                  "items": {
                    "type": "integer"
                  }
                },
                "count": {
                  "type": "integer",
                  "minimum": 0
                },
                "until": {
                  "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
                  "type": "string",
                  "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
                }
              },
              "required": [
                "@type",
                "frequency"
              ]
            }
          },
          "pidroid.app:seriesRecurrenceDates": {
            "type": "array",
            "items": {
              "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
              "type": "string",
              "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
            }
          },
          "pidroid.app:seriesExcludedDates": {
            "type": "array",
            "items": {
              "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
              "type": "string",
              "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
            }
          },
          "recurrenceOverrides": {
            "type": "object",
            "propertyNames": {
              "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
              "type": "string",
              "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
            },
            "additionalProperties": {
              "type": "object"
            }
          },
          "recurrenceId": {
            "description": "RFC 8984 section 1.4.5: a date-time with no offset.",
            "type": "string",
            "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?$"
          },
          "recurrenceIdTimeZone": {
            "description": "RFC 8984 section 1.4.8; null is a floating time.",
            "type": [
              "string",
              "null"
            ]
          },
          "status": {
            "enum": [
              "confirmed",
              "cancelled",
              "tentative"
            ]
          },
          "freeBusyStatus": {
            "enum": [
              "free",
              "busy"
            ]
          },
          "privacy": {
            "enum": [
              "public",
              "private",
              "secret"
            ]
          },
          "color": {
            "type": "string"
          },
          "replyTo": {
            "type": "object",
            "additionalProperties": {
              "type": "string"
            }
          },
          "participants": {
            "type": "object",
            "additionalProperties": {
              "description": "RFC 8984 section 4.4.6.",
              "type": "object",
              "properties": {
                "@type": {
                  "const": "Participant"
                },
                "name": {
                  "type": "string"
                },
                "email": {
                  "type": "string"
                },
                "description": {
                  "type": "string"
                },
                "sendTo": {
                  "type": "object",
                  "additionalProperties": {
                    "type": "string"
                  }
                },
                "kind": {
                  "type": "string"
                },
                "roles": {
                  "description": "A set of ids: each key's value is true.",
                  "type": "object",
                  "additionalProperties": {
                    "const": true
                  }
                },
                "participationStatus": {
                  "type": "string"
                },
                "expectReply": {
                  "type": "boolean"
                }
              },
              "required": [
                "@type",
                "roles"
              ]
            }
          },
          "alerts": {
            "type": "object",
            "additionalProperties": {
              "description": "RFC 8984 section 4.5.2. An Android reminder whose method has no JSCalendar action (SMS) keeps action \"display\" and its method as pidroid.app:method.",
              "type": "object",
              "properties": {
                "@type": {
                  "const": "Alert"
                },
                "trigger": {
                  "description": "An OffsetTrigger, an AbsoluteTrigger, or a trigger of another @type (RFC 8984's UnknownTrigger).",
                  "type": "object",
                  "properties": {
                    "@type": {
                      "type": "string"
                    }
                  },
                  "required": [
                    "@type"
                  ],
                  "if": {
                    "properties": {
                      "@type": {
                        "const": "OffsetTrigger"
                      }
                    },
                    "required": [
                      "@type"
                    ]
                  },
                  "then": {
                    "type": "object",
                    "properties": {
                      "@type": {
                        "const": "OffsetTrigger"
                      },
                      "offset": {
                        "description": "RFC 8984 section 1.4.7.",
                        "type": "string",
                        "pattern": "^[+-]?P(([0-9]+W([0-9]+D)?|[0-9]+D)(T([0-9]+H([0-9]+M([0-9]+(\\.[0-9]+)?S)?)?|[0-9]+M([0-9]+(\\.[0-9]+)?S)?|[0-9]+(\\.[0-9]+)?S))?|T([0-9]+H([0-9]+M([0-9]+(\\.[0-9]+)?S)?)?|[0-9]+M([0-9]+(\\.[0-9]+)?S)?|[0-9]+(\\.[0-9]+)?S))$"
                      },
                      "relativeTo": {
                        "enum": [
                          "start",
                          "end"
                        ]
                      }
                    },
                    "required": [
                      "@type",
                      "offset"
                    ]
                  },
                  "else": {
                    "if": {
                      "properties": {
                        "@type": {
                          "const": "AbsoluteTrigger"
                        }
                      },
                      "required": [
                        "@type"
                      ]
                    },
                    "then": {
                      "properties": {
                        "when": {
                          "description": "RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.",
                          "type": "string",
                          "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?Z$"
                        }
                      },
                      "required": [
                        "when"
                      ]
                    }
                  }
                },
                "action": {
                  "type": "string"
                },
                "acknowledged": {
                  "description": "RFC 8984 section 1.4.4: a date-time in UTC, ending in Z.",
                  "type": "string",
                  "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\\.[0-9]*[1-9])?Z$"
                }
              },
              "required": [
                "@type",
                "trigger"
              ]
            }
          },
          "mayInviteOthers": {
            "type": "boolean"
          },
          "hideAttendees": {
            "type": "boolean"
          }
        },
        "required": [
          "@type",
          "uid",
          "start"
        ],
        "dependentRequired": {
          "recurrenceId": [
            "recurrenceIdTimeZone"
          ],
          "recurrenceIdTimeZone": [
            "recurrenceId"
          ]
        },
        "if": {
          "required": [
            "recurrenceId"
          ]
        },
        "then": {
          "properties": {
            "recurrenceRules": false,
            "excludedRecurrenceRules": false,
            "recurrenceOverrides": false
          },
          "anyOf": [
            {
              "required": [
                "pidroid.app:seriesRecurrenceRules"
              ]
            },
            {
              "required": [
                "pidroid.app:seriesRecurrenceDates"
              ]
            },
            {
              "required": [
                "pidroid.app:rrule"
              ]
            }
          ]
        }
      }
    },
    "required": [
      "event"
    ]
  },
});

/** Each result's tool schema: the result, or `{error}`. Built once, so Durable compiles each once. */
const TOOL_SCHEMAS: { readonly [type: string]: JsonSchema } = deepFreeze(
  Object.fromEntries(
    Object.entries(SCHEMAS).map(([type, schema]) => [
      type,
      {
        oneOf: [schema, { type: "object", properties: { error: DEVICE_ERROR_SCHEMA }, required: ["error"] }],
      },
    ]),
  ),
);

/** The op `name` of source `path`, sent through `invoke`, with its builder, its schemas and its list pointer. */
function op<A extends object, R>(
  invoke: DeviceInvoke,
  verb: "read" | "call",
  path: string,
  name: string,
  result: string,
  listPointer?: string,
): DeviceOp<A, R> {
  const run = (args: A, context?: Context) => invoke(verb, path, name, args as JsonObject, context) as Promise<R>;
  return Object.assign(run, {
    request: (args: A) => deviceRequest(verb, path, name, args as JsonObject),
    schema: SCHEMAS[result],
    toolSchema: TOOL_SCHEMAS[result],
    ...(listPointer === undefined ? {} : { listPointer }),
  });
}

/**
 * The wrappers of every release source, sent through `invoke`: a source with one op is that op, named by its path's
 * last segment; a source with several is an object of its ops (P3).
 */
export function bindSources(invoke: DeviceInvoke) {
  return {
    /** `call /device/share` op `share` ("share a file or text with another app"), resolving with a `Shown`. */
    share: op<ShareArgs, Shown>(invoke, "call", "/device/share", "share", "Shown"),
    /** `call /device/notify` op `post` ("post a notification"), resolving with a `Shown`. */
    notify: op<NotifyArgs, Shown>(invoke, "call", "/device/notify", "post", "Shown"),
    /** `call /device/open` op `open` ("open a link in another app"), resolving with a `Shown`. */
    open: op<OpenArgs, Shown>(invoke, "call", "/device/open", "open", "Shown"),
    /** The ops of /device/calendar (Calendar). */
    calendar: {
      /** `read /device/calendar` op `list` ("read your calendar"), resolving with a `CalendarListResult`. */
      list: op<CalendarListArgs, CalendarListResult>(invoke, "read", "/device/calendar", "list", "CalendarListResult", "/calendars"),
      /** `read /device/calendar` op `events` ("read your calendar"), resolving with a `CalendarEventsResult`. */
      events: op<CalendarEventsArgs, CalendarEventsResult>(invoke, "read", "/device/calendar", "events", "CalendarEventsResult", "/events"),
      /** `read /device/calendar` op `search` ("read your calendar"), resolving with a `CalendarEventsResult`. */
      search: op<CalendarSearchArgs, CalendarEventsResult>(invoke, "read", "/device/calendar", "search", "CalendarEventsResult", "/events"),
      /** `read /device/calendar` op `event` ("read your calendar"), resolving with a `CalendarEventResult`. */
      event: op<CalendarEventArgs, CalendarEventResult>(invoke, "read", "/device/calendar", "event", "CalendarEventResult"),
    },
  };
}
