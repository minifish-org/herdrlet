// Linked only by agent-checks.py. Drive this process's own AppKit window.
// No global event tap, accessibility permission, or production test interface.
#import <AppKit/AppKit.h>

static NSView *labelled(NSView *view, NSString *label) {
    if ([view.accessibilityLabel isEqual:label]) return view;
    for (NSView *child in view.subviews) {
        NSView *match = labelled(child, label);
        if (match) return match;
    }
    return nil;
}

static void step(NSString *line) {
    NSWindow *window = NSApp.keyWindow;
    if (!window) {
        for (NSWindow *candidate in NSApp.windows) {
            if (candidate.visible && candidate.canBecomeKeyWindow && candidate.contentView.bounds.size.width > 400) {
                window = candidate;
                [window makeKeyWindow];
                break;
            }
        }
    }
    if (!window || !window.visible || window.contentView.bounds.size.width < 400) {
        puts("waiting");
        return;
    }
    NSArray<NSString *> *args = [line componentsSeparatedByString:@" "];
    NSInteger number = window.windowNumber;
    NSSize size = window.contentView.bounds.size;
    double time = NSProcessInfo.processInfo.systemUptime;
    if ([args[0] isEqual:@"window"]) {
        printf("%g %g\n", size.width, size.height);
        return;
    } else if ([args[0] isEqual:@"resize"] && args.count == 3) {
        [window setContentSize:NSMakeSize(args[1].doubleValue, args[2].doubleValue)];
    } else if ([args[0] isEqual:@"terminal"]) {
        NSView *pane = labelled(window.contentView, @"Terminal");
        if (!pane) {
            puts("waiting");
            return;
        }
        NSRect rect = [pane convertRect:pane.bounds toView:window.contentView];
        printf("%g %g %g\n", NSMinX(rect), NSWidth(rect), NSMinX(pane.visibleRect));
        return;
    } else if ([args[0] isEqual:@"find"]) {
        NSTextView *editor = (id)window.firstResponder;
        NSTextField *field = [editor isKindOfClass:NSTextView.class] ? (id)editor.delegate : nil;
        BOOL focused = [field isKindOfClass:NSTextField.class] &&
                       [field.placeholderAttributedString.string isEqual:@"Find in Terminal"];
        puts(focused ? "yes" : "no");
        return;
    } else if ([args[0] isEqual:@"key"] && args.count == 4) {
        NSString *text = args[2];
        NSEventModifierFlags flags = args[3].boolValue ? NSEventModifierFlagCommand : 0;
        for (int down = 1; down >= 0; down--) {
            NSEvent *event = [NSEvent keyEventWithType:down ? NSEventTypeKeyDown : NSEventTypeKeyUp
                location:NSZeroPoint modifierFlags:flags timestamp:time windowNumber:number
                context:nil characters:text charactersIgnoringModifiers:text isARepeat:NO
                keyCode:args[1].intValue];
            [NSApp sendEvent:event];
        }
    } else if ([args[0] isEqual:@"mark"] || [args[0] isEqual:@"commit"]) {
        // NSH's focused field editor and text area both subclass NSTextView.
        NSTextView *editor = (id)window.firstResponder;
        if (![editor isKindOfClass:NSTextView.class]) {
            printf("no text editor (first responder %s, key window %d)\n",
                   NSStringFromClass(editor.class).UTF8String ?: "nil", window.keyWindow);
            return;
        }
        NSString *text = args.count == 2 ? args[1] : @"";
        NSRange current = NSMakeRange(NSNotFound, 0);
        BOOL marking = [args[0] isEqual:@"mark"];
        if (marking) {
            [editor setMarkedText:text selectedRange:NSMakeRange(text.length, 0)
                 replacementRange:current];
            // Match NSH's test_compose. Empty preedit still needs an explicit
            // end of composition on AppKit even after removing the text.
            if (text.length == 0) [editor unmarkText];
        } else {
            [editor insertText:text replacementRange:current];
        }
        NSUInteger expected = marking ? text.length : 0;
        if (editor.hasMarkedText != (expected > 0) || editor.markedRange.length != expected) {
            printf("%s expected %lu marked, got %lu (hasMarkedText %d)\n",
                   NSStringFromClass(editor.class).UTF8String, (unsigned long)expected,
                   (unsigned long)editor.markedRange.length, editor.hasMarkedText);
            return;
        }
    } else if ([args[0] isEqual:@"point"] && args.count == 5) {
        NSPoint p = NSMakePoint(args[2].doubleValue, size.height - args[3].doubleValue);
        NSEventModifierFlags flags = args[4].boolValue ? NSEventModifierFlagShift : 0;
        NSEvent *event = [NSEvent mouseEventWithType:args[1].intValue location:p
            modifierFlags:flags timestamp:time windowNumber:number context:nil
            eventNumber:0 clickCount:1 pressure:1];
        [NSApp sendEvent:event];
    } else if ([args[0] isEqual:@"close"]) {
        [window performClose:nil];
    } else {
        abort();
    }
    puts("ok");
}

__attribute__((constructor)) static void start_driver(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            char buffer[128];
            while (fgets(buffer, sizeof buffer, stdin)) {
                @autoreleasepool {
                    NSString *line = [[NSString stringWithUTF8String:buffer]
                        stringByTrimmingCharactersInSet:NSCharacterSet.newlineCharacterSet];
                    dispatch_sync(dispatch_get_main_queue(), ^{ step(line); });
                    fflush(stdout);
                }
            }
        });
    });
}
