#import "ObjCExceptionCatcher.h"

NSErrorDomain const SimbiObjCExceptionDomain = @"app.getsimbi.ObjCException";

@implementation SimbiObjC

+ (BOOL)catchException:(NS_NOESCAPE void (^)(void))block error:(NSError **)error {
    @try {
        block();
        return YES;
    } @catch (NSException *exception) {
        if (error) {
            *error = [NSError errorWithDomain:SimbiObjCExceptionDomain
                                         code:1
                                     userInfo:@{
                                         NSLocalizedDescriptionKey : exception.reason ?: exception.name,
                                         @"ExceptionName" : exception.name,
                                     }];
        }
        return NO;
    }
}

@end
