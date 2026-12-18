// The Mac's calendar store, for Rust: plain C functions that hand back JSON.
// EventKit's completion blocks and notifications are simpler here than through
// objc2 and block2 from Rust. Built with ARC (build.rs).
//
// Nothing here leaves the process: the JSON goes straight to Calenbear's own
// Rust, which draws it.

#import <AppKit/AppKit.h>
#import <EventKit/EventKit.h>
#import <Foundation/Foundation.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static EKEventStore *shared_store(void) {
  static EKEventStore *store;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    store = [[EKEventStore alloc] init];
  });
  return store;
}

// 0 not asked yet, 1 restricted, 2 denied, 3 full access, 4 write only.
int32_t calenbear_authorization_status(void) {
  return (int32_t)[EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent];
}

typedef void (*calenbear_access_done)(bool granted, void *context);

// Asks for full access (macOS shows its prompt the first time). `done` runs
// once, on a background queue.
void calenbear_request_access(calenbear_access_done done, void *context) {
  [shared_store() requestFullAccessToEventsWithCompletion:^(BOOL granted, NSError *error) {
    (void)error;
    done(granted ? true : false, context);
  }];
}

typedef void (*calenbear_changed)(void *context);

// Calls `changed` whenever the store changes (an account synced, an event
// edited anywhere). Called once per launch; the observer lives as long as the
// app. Changes come in bursts with no detail, so the Rust side debounces.
void calenbear_watch_changes(calenbear_changed changed, void *context) {
  [[NSNotificationCenter defaultCenter]
      addObserverForName:EKEventStoreChangedNotification
                  object:shared_store()
                   queue:nil
              usingBlock:^(NSNotification *note) {
                (void)note;
                changed(context);
              }];
}

static char *copy_json(id object) {
  NSError *error = nil;
  NSData *data = [NSJSONSerialization dataWithJSONObject:object options:0 error:&error];
  if (data == nil) {
    return NULL;
  }
  char *out = malloc(data.length + 1);
  if (out == NULL) {
    return NULL;
  }
  memcpy(out, data.bytes, data.length);
  out[data.length] = 0;
  return out;
}

void calenbear_free_string(char *text) { free(text); }

static NSNumber *rgb_of(CGColorRef color) {
  if (color == NULL) {
    return @(0x8E8E93);
  }
  NSColor *srgb = [[NSColor colorWithCGColor:color] colorUsingColorSpace:[NSColorSpace sRGBColorSpace]];
  if (srgb == nil) {
    return @(0x8E8E93);
  }
  uint32_t r = (uint32_t)lround(fmin(fmax(srgb.redComponent, 0), 1) * 255);
  uint32_t g = (uint32_t)lround(fmin(fmax(srgb.greenComponent, 0), 1) * 255);
  uint32_t b = (uint32_t)lround(fmin(fmax(srgb.blueComponent, 0), 1) * 255);
  return @((r << 16) | (g << 8) | b);
}

static NSString *kind_of(EKCalendar *calendar) {
  switch (calendar.type) {
    case EKCalendarTypeSubscription:
      return @"Subscription";
    case EKCalendarTypeBirthday:
      return @"Birthdays";
    default:
      return @"Regular";
  }
}

// Every event calendar: [{id, title, account, color, kind}].
char *calenbear_copy_calendars_json(void) {
  @autoreleasepool {
    NSMutableArray *out = [NSMutableArray array];
    for (EKCalendar *calendar in [shared_store() calendarsForEntityType:EKEntityTypeEvent]) {
      [out addObject:@{
        @"id" : calendar.calendarIdentifier ?: @"",
        @"title" : calendar.title ?: @"",
        @"account" : calendar.source.title ?: @"",
        @"color" : rgb_of(calendar.CGColor),
        @"kind" : kind_of(calendar),
      }];
    }
    return copy_json(out);
  }
}

static NSString *participation_of(EKEvent *event) {
  EKParticipant *me = nil;
  for (EKParticipant *attendee in event.attendees ?: @[]) {
    if (attendee.isCurrentUser) {
      me = attendee;
      break;
    }
  }
  if (me == nil) {
    return @"NotInvited";
  }
  switch (me.participantStatus) {
    case EKParticipantStatusAccepted:
      return @"Accepted";
    case EKParticipantStatusDeclined:
      return @"Declined";
    case EKParticipantStatusTentative:
      return @"Tentative";
    case EKParticipantStatusPending:
      return @"Pending";
    default:
      return @"NotInvited";
  }
}

static id or_null(NSString *text) {
  return text.length > 0 ? (id)text : (id)[NSNull null];
}

static NSString *email_of(EKParticipant *participant) {
  NSURL *url = participant.URL;
  if ([url.scheme caseInsensitiveCompare:@"mailto"] == NSOrderedSame) {
    return url.resourceSpecifier.stringByRemovingPercentEncoding ?: url.resourceSpecifier;
  }
  return nil;
}

static NSString *answer_of(EKParticipant *participant) {
  switch (participant.participantStatus) {
    case EKParticipantStatusAccepted:
      return @"Accepted";
    case EKParticipantStatusDeclined:
      return @"Declined";
    case EKParticipantStatusTentative:
      return @"Tentative";
    default:
      return @"Pending";
  }
}

// People and groups on the guest list (rooms and equipment left out):
// [{name, email, answer, optional, organizer, is_me}]. Flags as @YES/@NO:
// @(a == b) is an int, which the JSON writes as 0 or 1, not a boolean.
static NSArray *guests_of(EKEvent *event) {
  NSMutableArray *out = [NSMutableArray array];
  NSURL *organizer = event.organizer.URL;
  for (EKParticipant *guest in event.attendees ?: @[]) {
    if (guest.participantType == EKParticipantTypeRoom ||
        guest.participantType == EKParticipantTypeResource ||
        guest.participantRole == EKParticipantRoleNonParticipant) {
      continue;
    }
    [out addObject:@{
      @"name" : or_null(guest.name),
      @"email" : or_null(email_of(guest)),
      @"answer" : answer_of(guest),
      @"optional" : (guest.participantRole == EKParticipantRoleOptional ? @YES : @NO),
      @"organizer" : (organizer != nil && [guest.URL isEqual:organizer] ? @YES : @NO),
      @"is_me" : (guest.isCurrentUser ? @YES : @NO),
    }];
  }
  return out;
}

// Every occurrence overlapping [starts_at, ends_at) (unix seconds), in every
// calendar: [{id, invite_uid, calendar_id, title, starts_at, ends_at, all_day,
// location, notes, url, participation, guests}]. Run it off the main thread.
char *calenbear_copy_events_json(double starts_at, double ends_at) {
  @autoreleasepool {
    EKEventStore *store = shared_store();
    NSDate *from = [NSDate dateWithTimeIntervalSince1970:starts_at];
    NSDate *to = [NSDate dateWithTimeIntervalSince1970:ends_at];
    NSPredicate *predicate = [store predicateForEventsWithStartDate:from endDate:to calendars:nil];
    NSMutableArray *out = [NSMutableArray array];
    for (EKEvent *event in [store eventsMatchingPredicate:predicate]) {
      NSDate *occurrence = event.occurrenceDate ?: event.startDate;
      NSString *id = [NSString stringWithFormat:@"%@|%.0f", event.eventIdentifier ?: @"",
                                                occurrence.timeIntervalSince1970];
      NSString *link = event.URL.absoluteString;
      [out addObject:@{
        @"id" : id,
        @"invite_uid" : or_null(event.calendarItemExternalIdentifier),
        @"calendar_id" : event.calendar.calendarIdentifier ?: @"",
        @"title" : event.title ?: @"",
        @"starts_at" : @((int64_t)floor(event.startDate.timeIntervalSince1970)),
        @"ends_at" : @((int64_t)ceil(event.endDate.timeIntervalSince1970)),
        @"all_day" : @(event.allDay),
        @"location" : or_null(event.location),
        @"notes" : or_null(event.notes),
        @"url" : or_null(link),
        @"participation" : participation_of(event),
        @"guests" : guests_of(event),
      }];
    }
    return copy_json(out);
  }
}
