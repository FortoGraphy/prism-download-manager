// Only for the tests in isim (0.33). Its +[NSThread callStackReturnAddresses], which XCTest asks when an
// expectation fails, crashes in a function of Swift's concurrency: one failed expectation in an async test
// ended the whole run. The file and the line of a failure come from the compiler, so an empty list is enough.
#include <objc/message.h>
#include <objc/runtime.h>

static id none(id self, SEL name) {
  return ((id(*)(id, SEL))objc_msgSend)((id)objc_getClass("NSArray"), sel_registerName("array"));
}

__attribute__((constructor)) static void start(void) {
  Class thread = objc_getClass("NSThread");
  Method calls = thread ? class_getClassMethod(thread, sel_registerName("callStackReturnAddresses")) : 0;
  if (calls) method_setImplementation(calls, (IMP)none);
}
