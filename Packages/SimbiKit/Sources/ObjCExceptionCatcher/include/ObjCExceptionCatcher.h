#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

/// Error domain of an Objective-C exception caught by `SimbiObjC`.
extern NSErrorDomain const SimbiObjCExceptionDomain;

/// Swift cannot catch Objective-C exceptions. One raised under a Swift frame
/// unwinds straight through it, and when AppKit then swallows it on the main
/// thread the interrupted Swift task leaves the concurrency runtime corrupt
/// (Simbi 1.2.2 crashed in SwiftUI hit-testing seconds later). AVFAudio raises
/// them for misconfiguration, such as an input tap whose format disagrees with
/// the hardware, so calls that can raise go through here.
@interface SimbiObjC : NSObject

/// Runs `block`. An Objective-C exception it raises is returned as an error
/// in `SimbiObjCExceptionDomain` whose description is the exception's reason.
/// Keep the block to the single raising call: Swift state it was building is
/// abandoned, not unwound.
+ (BOOL)catchException:(NS_NOESCAPE void (^)(void))block error:(NSError **)error;

@end

NS_ASSUME_NONNULL_END
