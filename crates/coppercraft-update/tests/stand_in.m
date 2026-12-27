// Stands in for the app in a test of the Mac updater: the real updater bridge without a window.
//   stand-in <feed address> <seconds to run> [restart | <feed address to change to>]
// Without arguments, as an update opens it, it leaves the file "reopened" beside the app and ends.
#import <AppKit/AppKit.h>

bool coppercraft_update_start(const char *feed, void (*changed)(void));
void coppercraft_update_look(void);
int coppercraft_update_state(double *checked, uint64_t *received, uint64_t *expected, char *text, size_t size);
bool coppercraft_update_restart(void);

// How often the bridge told of a download, and the last it said.
static int steps;
static uint64_t received, expected;

static void changed(void) {
    char text[512];
    double checked;
    uint64_t now, of;
    if (coppercraft_update_state(&checked, &now, &of, text, sizeof text) == 6) {
        steps++;
        received = now;
        expected = of;
    }
}

int main(int argc, const char *argv[]) {
    @autoreleasepool {
        if (argc < 3) {
            NSURL *beside = [NSBundle.mainBundle.bundleURL URLByDeletingLastPathComponent];
            return ![NSData.data writeToURL:[beside URLByAppendingPathComponent:@"reopened"] atomically:YES];
        }
        NSApplication *app = NSApplication.sharedApplication;
        app.activationPolicy = NSApplicationActivationPolicyProhibited;
        const char *feed = argv[1];
        dispatch_async(dispatch_get_main_queue(), ^{
            printf("started %d\n", coppercraft_update_start(feed, changed));
        });
        if (argc > 3 && !strncmp(argv[3], "http", 4)) {
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
                coppercraft_update_start(argv[3], changed);
                coppercraft_update_look();
            });
        }
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, atoi(argv[2]) * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
            NSUInteger windows = 0;
            for (NSWindow *w in app.windows) windows += w.visible;
            char text[512] = "";
            double checked = 0;
            uint64_t unused[2];
            int state = coppercraft_update_state(&checked, unused, unused + 1, text, sizeof text);
            printf("download %d %llu %llu\nwindows %lu\nstate %d %d %s\n", steps, received, expected, windows, state, checked > 0, text);
            fflush(stdout);
            // Sparkle asks the app to quit; if it does not, the test sees no new version opened.
            if (argc > 3 && !strcmp(argv[3], "restart") && coppercraft_update_restart()) return;
            [app terminate:nil];
        });
        [app run];
    }
}
