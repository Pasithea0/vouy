#import <Foundation/Foundation.h>
#include <string.h>

int vouy_objc_try(void (*fn)(void *), void *ctx, char *err_buf, size_t err_cap) {
    @try {
        fn(ctx);
        return 1;
    } @catch (NSException *ex) {
        if (err_buf && err_cap > 0) {
            NSString *msg = ex.reason ?: ex.name ?: @"Audio error";
            const char *utf8 = [msg UTF8String];
            if (utf8) {
                strncpy(err_buf, utf8, err_cap - 1);
                err_buf[err_cap - 1] = '\0';
            } else {
                err_buf[0] = '\0';
            }
        }
        return 0;
    }
}
