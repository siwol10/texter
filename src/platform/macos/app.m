// texter macOS 계층 (AppKit). 공통 로직은 Rust 코어(texter_core.h)를 부른다.
//
// - 키 입력: CGEventTap (듣기 전용). "입력 모니터링" 권한이 필요하다.
// - 마우스 클릭(설정에서 켰을 때만): 왼쪽 · 오른쪽 누름만 받는 듣기 전용 탭을 따로 만든다.
//   이동은 받지 않으므로 마우스를 움직여도 깨어나지 않고, 끄면 탭을 없앤다.
// - 캐릭터: 테두리 없는 비활성 NSPanel + CALayer. 클릭해도 앱이 앞으로 오지 않는다.
// - 메뉴 막대 아이콘 · 메뉴, 설정 창(열 때 생성 · 닫으면 해제), 권한 안내 창, 경고 창.
// - 로그인 시 자동 실행: ~/Library/LaunchAgents/com.siwol10.texter.plist
//
// 메모리 관리는 ARC. 모든 UI 는 메인 스레드에서만 다룬다.

#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>
#import <QuartzCore/QuartzCore.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

#include "texter_core.h"

static NSString *const kBundleId = @"com.siwol10.texter";
static NSString *const kShowSettingsNote = @"com.siwol10.texter.show-settings";
static NSString *const kGitHub = @"https://github.com/siwol10/texter";
static const CGFloat kScreenMargin = 16;

// ---- 색 (디자인의 macOS 팔레트) ----
static NSColor *RGB(uint32_t c) {
    return [NSColor colorWithSRGBRed:((c >> 16) & 255) / 255.0
                               green:((c >> 8) & 255) / 255.0
                                blue:(c & 255) / 255.0
                               alpha:1];
}
#define C_WINDOW 0xF2F2F4
#define C_CARD 0xFFFFFF
#define C_BORDER 0xE3E3E6
#define C_TEXT 0x1D1D1F
#define C_MUTED 0x6E6E73
#define C_PANEL 0xF7F7F8
#define C_BANNER 0xE9F2FD

@class TXApp;
static TXApp *g_app;
static CFMachPortRef g_tap;
static CFMachPortRef g_mtap;        // 마우스 클릭 탭 (켰을 때만)
static CFRunLoopSourceRef g_msrc;
static double g_start;

static double nowSeconds(void) { return CACurrentMediaTime() - g_start; }

static NSString *fmtNum(double v) {
    NSString *s = [NSString stringWithFormat:@"%.1f", v];
    return [s hasSuffix:@".0"] ? [s substringToIndex:s.length - 2] : s;
}

// ============================================================================
// 프레임 버퍼: Rust 가 그린 프레임을 복사 없이 CGImage 로 쓴다.
// 마지막 CGImage 가 사라질 때 Rust 메모리를 해제한다.
// ============================================================================

@interface TXFrames : NSObject {
  @public
    TxAnim *anim;
}
@end
@implementation TXFrames
- (void)dealloc {
    tx_anim_free(anim);
}
@end

static void releaseFrames(void *info, const void *data, size_t size) {
    (void)data;
    (void)size;
    CFRelease(info);
}

static NSArray *imagesFor(TXFrames *frames) {
    TxAnim *a = frames->anim;
    size_t n = tx_anim_count(a);
    size_t w = tx_anim_width(a), h = tx_anim_height(a);
    CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    NSMutableArray *out = [NSMutableArray arrayWithCapacity:n];
    for (size_t i = 0; i < n; i++) {
        CGDataProviderRef p = CGDataProviderCreateWithData((void *)CFBridgingRetain(frames), tx_anim_pixels(a, i),
                                                           w * h * 4, releaseFrames);
        CGImageRef img = CGImageCreate(w, h, 8, 32, w * 4, cs,
                                       kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little, p, NULL,
                                       false, kCGRenderingIntentDefault);
        CGDataProviderRelease(p);
        if (img) [out addObject:(__bridge_transfer id)img];
    }
    CGColorSpaceRelease(cs);
    return out;
}

static NSImage *iconImage(CGFloat points, BOOL templ) {
    CGFloat scale = 2;
    uint32_t px = (uint32_t)(points * scale);
    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                    pixelsWide:px
                                                                    pixelsHigh:px
                                                                 bitsPerSample:8
                                                               samplesPerPixel:4
                                                                      hasAlpha:YES
                                                                      isPlanar:NO
                                                                colorSpaceName:NSDeviceRGBColorSpace
                                                                   bytesPerRow:px * 4
                                                                  bitsPerPixel:32];
    tx_icon_rgba(px, templ, rep.bitmapData);
    rep.size = NSMakeSize(points, points);
    NSImage *img = [[NSImage alloc] initWithSize:NSMakeSize(points, points)];
    [img addRepresentation:rep];
    img.template = templ;
    return img;
}

static NSInteger ask(NSAlertStyle style, NSString *title, NSString *text, NSArray<NSString *> *buttons) {
    NSAlert *a = [NSAlert new];
    a.alertStyle = style;
    a.messageText = title;
    a.informativeText = text;
    for (NSString *b in buttons) [a addButtonWithTitle:b];
    [NSApp activateIgnoringOtherApps:YES];
    return [a runModal] - NSAlertFirstButtonReturn;
}

// ============================================================================
// 뷰들
// ============================================================================

@interface TXPanel : NSPanel
@end
@implementation TXPanel
- (BOOL)canBecomeKeyWindow {
    return NO;
}
- (BOOL)canBecomeMainWindow {
    return NO;
}
@end

@interface TXCharView : NSView
@end

@interface TXFlippedView : NSView
@property(nonatomic) CGFloat oy; // 첫 실행 안내만큼 아래로
@end

@interface TXPreviewView : NSView
@end

@interface TXChipView : NSView
@property(nonatomic, copy) NSString *label;
@end

@interface TXSettingsWindow : NSWindow
@end
@implementation TXSettingsWindow
- (void)cancelOperation:(id)sender {
    [self performClose:sender];
}
@end

// ============================================================================
// 앱
// ============================================================================

@interface TXApp : NSObject <NSApplicationDelegate, NSMenuDelegate, NSWindowDelegate, NSTextFieldDelegate> {
  @public
    TxConfig _cfg;
    TxEngine *_engine;
    TxInfo _info;
    NSPoint _dragOffset;
    BOOL _dragging;
}
@property(nonatomic, copy) NSString *cfgDir;
// 캐릭터
@property(nonatomic, strong) TXPanel *panel;
@property(nonatomic, strong) TXCharView *charView;
@property(nonatomic, strong) TXFrames *frames;
@property(nonatomic, strong) NSArray *images;
@property(nonatomic, copy) NSString *charPath;
@property(nonatomic) CGFloat charScale;
@property(nonatomic, strong) NSTimer *animTimer;
@property(nonatomic) BOOL loading;
// 메뉴 막대
@property(nonatomic, strong) NSStatusItem *statusItem;
// 권한 안내
@property(nonatomic, strong) NSWindow *permWindow;
@property(nonatomic, strong) NSTimer *permTimer;
// 설정 창
@property(nonatomic, strong) TXSettingsWindow *settings;
@property(nonatomic, strong) NSTimer *meterTimer;
@property(nonatomic, strong) NSTimer *scaleTimer;
@property(nonatomic, strong) NSTimer *previewTimer;
@property(nonatomic) BOOL previewPlaying;
@property(nonatomic) size_t previewFrame;
@property(nonatomic) BOOL advOpen;
@property(nonatomic, strong) TXPreviewView *preview;
@property(nonatomic, strong) NSTextField *nameLabel, *infoLabel, *scaleValue, *baseValue, *rateLabel, *multLabel,
    *minLabel, *maxLabel, *minCap, *maxCap, *permStatus;
@property(nonatomic, strong) NSButton *previewButton, *fileButton, *resetPosButton, *advButton, *permButton;
@property(nonatomic, strong) NSSlider *scaleSlider, *baseSlider;
@property(nonatomic, strong) NSSwitch *lockSwitch, *autoSwitch, *pauseSwitch, *mouseSwitch;
@property(nonatomic, strong) NSTextField *testLabel;
@property(nonatomic, strong) NSTextField *testField, *minField, *maxField;
@property(nonatomic, strong) TXChipView *chip;
@property(nonatomic, strong) NSProgressIndicator *bar;
- (void)onTyped;
- (NSMenu *)buildMenu:(BOOL)header;
- (void)charMouseDown;
- (void)charMouseDragged;
- (void)charMouseUp;
- (BOOL)isTransparentAt:(NSPoint)p;
- (void)drawPreviewIn:(NSRect)r;
- (void)onClickedAt:(CGPoint)p;
@end

// ---- 키 입력 (CGEventTap) ----

static CGEventRef tapCallback(CGEventTapProxy proxy, CGEventType type, CGEventRef event, void *info) {
    (void)proxy;
    (void)info;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        // 시스템이 탭을 껐다: 다시 켠다 (일시정지 중이 아니면)
        if (g_tap && !g_app->_cfg.paused) CGEventTapEnable(g_tap, true);
        return event;
    }
    if (type == kCGEventKeyDown) {
        uint16_t code = (uint16_t)CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
        bool rep = CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat) != 0;
        CGEventFlags f = CGEventGetFlags(event);
        if (tx_key_counted(code, (f & kCGEventFlagMaskCommand) != 0, (f & kCGEventFlagMaskControl) != 0,
                           (f & kCGEventFlagMaskAlternate) != 0, rep)) {
            [g_app onTyped];
        }
    }
    return event;
}

// ---- 마우스 클릭 (CGEventTap, 누름만) ----

static CGEventRef mouseTapCallback(CGEventTapProxy proxy, CGEventType type, CGEventRef event, void *info) {
    (void)proxy;
    (void)info;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        if (g_mtap) CGEventTapEnable(g_mtap, true);
        return event;
    }
    if (type == kCGEventLeftMouseDown || type == kCGEventRightMouseDown) {
        [g_app onClickedAt:CGEventGetLocation(event)];
    }
    return event;
}

@implementation TXCharView
- (BOOL)acceptsFirstMouse:(NSEvent *)e {
    return YES;
}
- (BOOL)isOpaque {
    return NO;
}
- (NSView *)hitTest:(NSPoint)p {
    NSPoint local = [self convertPoint:p fromView:self.superview];
    if (!NSPointInRect(local, self.bounds) || [g_app isTransparentAt:local]) return nil;
    return self;
}
- (void)mouseDown:(NSEvent *)e {
    [g_app charMouseDown];
}
- (void)mouseDragged:(NSEvent *)e {
    [g_app charMouseDragged];
}
- (void)mouseUp:(NSEvent *)e {
    [g_app charMouseUp];
}
- (void)rightMouseDown:(NSEvent *)e {
    [NSMenu popUpContextMenu:[g_app buildMenu:NO] withEvent:e forView:self];
}
@end

@implementation TXFlippedView
- (BOOL)isFlipped {
    return YES;
}
static void roundBox(NSRect r, uint32_t fill, uint32_t border, CGFloat radius) {
    NSBezierPath *p = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(r, 0.5, 0.5) xRadius:radius yRadius:radius];
    [RGB(fill) setFill];
    [p fill];
    [RGB(border) setStroke];
    p.lineWidth = 1;
    [p stroke];
}
- (void)drawRect:(NSRect)dirty {
    [RGB(C_WINDOW) setFill];
    NSRectFill(self.bounds);
    CGFloat oy = self.oy;
    if (oy > 0) roundBox(NSMakeRect(20, 12, 720, 48), C_BANNER, 0xC3DAF3, 8);
    roundBox(NSMakeRect(20, 38 + oy, 300, 340), C_CARD, C_BORDER, 10);
    roundBox(NSMakeRect(20, 418 + oy, 300, 170), C_CARD, C_BORDER, 10);
    roundBox(NSMakeRect(336, 38 + oy, 404, 430), C_CARD, C_BORDER, 10);
    roundBox(NSMakeRect(336, 508 + oy, 404, 166), C_CARD, C_BORDER, 10);
    roundBox(NSMakeRect(352, 204 + oy, 372, 156), C_PANEL, C_BORDER, 8);
    [RGB(0xECECEE) setFill];
    NSRectFill(NSMakeRect(352, 100 + oy, 372, 1));
    NSRectFill(NSMakeRect(352, 558 + oy, 372, 1));
    NSRectFill(NSMakeRect(352, 618 + oy, 372, 1));
    NSRectFill(NSMakeRect(0, 690 + oy, self.bounds.size.width, 1));
    NSDictionary *h = @{
        NSFontAttributeName : [NSFont systemFontOfSize:13 weight:NSFontWeightSemibold],
        NSForegroundColorAttributeName : RGB(C_TEXT)
    };
    [@"캐릭터" drawAtPoint:NSMakePoint(24, 14 + oy) withAttributes:h];
    [@"표시" drawAtPoint:NSMakePoint(24, 394 + oy) withAttributes:h];
    [@"반응 속도" drawAtPoint:NSMakePoint(340, 14 + oy) withAttributes:h];
    [@"일반" drawAtPoint:NSMakePoint(340, 484 + oy) withAttributes:h];
}
@end

@implementation TXPreviewView
- (BOOL)isFlipped {
    return YES;
}
- (void)drawRect:(NSRect)dirty {
    [g_app drawPreviewIn:self.bounds];
}
@end

@implementation TXChipView
- (void)drawRect:(NSRect)dirty {
    uint32_t bg = 0xECECEE, fg = 0x3A3A3C;
    if ([self.label isEqualToString:@"재생"]) {
        bg = 0xD7E7FB;
        fg = 0x0A4A9C;
    } else if ([self.label isEqualToString:@"마무리"]) {
        bg = 0xFDEBD3;
        fg = 0x7A4100;
    }
    NSRect r = self.bounds;
    [RGB(bg) setFill];
    [[NSBezierPath bezierPathWithRoundedRect:r xRadius:r.size.height / 2 yRadius:r.size.height / 2] fill];
    NSDictionary *a = @{
        NSFontAttributeName : [NSFont systemFontOfSize:11 weight:NSFontWeightSemibold],
        NSForegroundColorAttributeName : RGB(fg)
    };
    NSSize s = [self.label ?: @"" sizeWithAttributes:a];
    [self.label ?: @"" drawAtPoint:NSMakePoint((r.size.width - s.width) / 2, (r.size.height - s.height) / 2)
                    withAttributes:a];
}
@end

@implementation TXApp

// ---- 시작 ----

- (void)applicationDidFinishLaunching:(NSNotification *)n {
    // 이미 실행 중이면 그쪽 설정 창을 열게 하고 끝낸다
    NSString *bid = NSBundle.mainBundle.bundleIdentifier ?: kBundleId;
    for (NSRunningApplication *other in [NSRunningApplication runningApplicationsWithBundleIdentifier:bid]) {
        if (other.processIdentifier != NSProcessInfo.processInfo.processIdentifier) {
            [NSDistributedNotificationCenter.defaultCenter postNotificationName:kShowSettingsNote
                                                                         object:nil
                                                                       userInfo:nil
                                                             deliverImmediately:YES];
            [NSApp terminate:nil];
            return;
        }
    }
    [NSDistributedNotificationCenter.defaultCenter addObserver:self
                                                      selector:@selector(openSettings:)
                                                          name:kShowSettingsNote
                                                        object:nil];
    [NSNotificationCenter.defaultCenter addObserver:self
                                           selector:@selector(screensChanged:)
                                               name:NSApplicationDidChangeScreenParametersNotification
                                             object:nil];
    [self buildMainMenu];

    char dir[1024] = {0};
    tx_config_dir(dir, sizeof dir);
    self.cfgDir = [NSString stringWithUTF8String:dir];
    tx_config_load(dir, &_cfg);
    _engine = tx_engine_new();
    [self applySpeed];
    if (_cfg.autostart) [self writeAgent:YES]; // .app 을 옮겼을 수 있으므로 경로를 다시 쓴다

    self.statusItem = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
    self.statusItem.button.image = iconImage(18, YES);
    self.statusItem.button.toolTip = @"texter";
    NSMenu *m = [NSMenu new];
    m.delegate = self;
    self.statusItem.menu = m;

    // 저장된 캐릭터가 있으면 띄우고, 없으면 첫 실행 (설정 창)
    BOOL hasCharacter = NO;
    if (_cfg.character[0]) {
        NSString *path = [self.cfgDir stringByAppendingPathComponent:@(_cfg.character)];
        hasCharacter = [self loadCharacterAt:path];
    }
    if (hasCharacter) {
        [self ensureInputPermission];
    } else {
        [self showSettings:YES];
    }
}

- (BOOL)applicationShouldHandleReopen:(NSApplication *)s hasVisibleWindows:(BOOL)v {
    [self openSettings:nil];
    return NO;
}

- (void)applicationWillTerminate:(NSNotification *)n {
    [self savePosition];
}

- (void)buildMainMenu {
    // 메뉴 막대 앱이라 보이지 않지만, 설정 창의 ⌘C · ⌘V · ⌘W · ⌘Q 를 위해 필요하다
    NSMenu *main = [NSMenu new];
    NSMenuItem *appItem = [main addItemWithTitle:@"" action:nil keyEquivalent:@""];
    NSMenu *appMenu = [NSMenu new];
    [appMenu addItemWithTitle:@"texter 종료" action:@selector(terminate:) keyEquivalent:@"q"];
    appItem.submenu = appMenu;
    NSMenuItem *editItem = [main addItemWithTitle:@"" action:nil keyEquivalent:@""];
    NSMenu *edit = [[NSMenu alloc] initWithTitle:@"편집"];
    [edit addItemWithTitle:@"실행 취소" action:@selector(undo:) keyEquivalent:@"z"];
    [edit addItemWithTitle:@"잘라내기" action:@selector(cut:) keyEquivalent:@"x"];
    [edit addItemWithTitle:@"복사" action:@selector(copy:) keyEquivalent:@"c"];
    [edit addItemWithTitle:@"붙여넣기" action:@selector(paste:) keyEquivalent:@"v"];
    [edit addItemWithTitle:@"모두 선택" action:@selector(selectAll:) keyEquivalent:@"a"];
    editItem.submenu = edit;
    NSMenuItem *winItem = [main addItemWithTitle:@"" action:nil keyEquivalent:@""];
    NSMenu *win = [[NSMenu alloc] initWithTitle:@"윈도우"];
    [win addItemWithTitle:@"닫기" action:@selector(performClose:) keyEquivalent:@"w"];
    winItem.submenu = win;
    NSApp.mainMenu = main;
}

- (void)saveConfig {
    tx_config_save(self.cfgDir.fileSystemRepresentation, &_cfg);
}

- (void)applySpeed {
    tx_engine_set_speed(_engine, _cfg.base_rate, _cfg.min_mult, _cfg.max_mult);
}

// ---- 캐릭터 창 ----

- (NSScreen *)primaryScreen {
    return NSScreen.screens.firstObject ?: NSScreen.mainScreen;
}

- (BOOL)isOnScreen:(NSRect)r {
    for (NSScreen *s in NSScreen.screens) {
        if (NSIntersectsRect(s.frame, r)) return YES;
    }
    return NO;
}

- (NSPoint)defaultOriginFor:(NSSize)size {
    NSRect v = self.primaryScreen.visibleFrame;
    return NSMakePoint(NSMaxX(v) - size.width - kScreenMargin, NSMinY(v) + kScreenMargin);
}

/// 저장된 캐릭터 파일로 창을 만든다. 실패하면 NO (첫 실행 상태).
- (BOOL)loadCharacterAt:(NSString *)path {
    NSData *data = [NSData dataWithContentsOfFile:path];
    if (!data) return NO;
    TxInfo info;
    if (tx_image_probe(data.bytes, data.length, &info, NULL, 0) != 0) return NO;
    CGFloat scale = self.primaryScreen.backingScaleFactor;
    if (_cfg.has_position) {
        for (NSScreen *s in NSScreen.screens) {
            if (NSPointInRect(NSMakePoint(_cfg.pos_x, _cfg.pos_y), s.frame)) scale = s.backingScaleFactor;
        }
    }
    uint32_t w, h;
    tx_display_size(info.width, info.height, _cfg.scale_percent, scale, &w, &h);
    TxAnim *a = tx_image_render(data.bytes, data.length, w, h);
    if (!a) return NO;
    _info = info;
    self.charPath = path;
    [self installAnim:a scale:scale firstTime:YES];
    return YES;
}

/// 새로 그린 프레임으로 바꾼다 (처음 · 크기 변경 · 새 캐릭터). 크기가 바뀌면 아래쪽 가운데를 기준으로.
- (void)installAnim:(TxAnim *)a scale:(CGFloat)scale firstTime:(BOOL)first {
    TXFrames *frames = [TXFrames new];
    frames->anim = a;
    NSArray *images = imagesFor(frames);
    size_t n = tx_anim_count(a);
    BOOL newDelays = first || !self.frames || n != tx_anim_count(self.frames->anim);
    if (newDelays) {
        uint32_t *d = calloc(n, sizeof(uint32_t));
        for (size_t i = 0; i < n; i++) d[i] = tx_anim_delay_ms(a, i);
        tx_engine_set_delays(_engine, d, n);
        free(d);
        [self.animTimer invalidate];
        self.animTimer = nil;
    }
    NSSize size = NSMakeSize(tx_anim_width(a) / scale, tx_anim_height(a) / scale);
    self.frames = frames;
    self.images = images;
    self.charScale = scale;

    if (!self.panel) {
        NSPoint origin = [self defaultOriginFor:size];
        if (_cfg.has_position) {
            NSRect saved = NSMakeRect(_cfg.pos_x, _cfg.pos_y, size.width, size.height);
            if ([self isOnScreen:saved]) origin = saved.origin;
        }
        TXPanel *p = [[TXPanel alloc] initWithContentRect:(NSRect){origin, size}
                                                styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                                                  backing:NSBackingStoreBuffered
                                                    defer:NO];
        p.opaque = NO;
        p.backgroundColor = NSColor.clearColor;
        p.hasShadow = NO;
        p.level = NSStatusWindowLevel;
        p.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorStationary |
                               NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorIgnoresCycle;
        p.hidesOnDeactivate = NO;
        p.releasedWhenClosed = NO;
        p.floatingPanel = YES;
        p.becomesKeyOnlyIfNeeded = YES;
        TXCharView *v = [[TXCharView alloc] initWithFrame:(NSRect){NSZeroPoint, size}];
        v.wantsLayer = YES;
        v.layer.contentsGravity = kCAGravityResize;
        p.contentView = v;
        self.panel = p;
        self.charView = v;
        [NSNotificationCenter.defaultCenter addObserver:self
                                               selector:@selector(backingChanged:)
                                                   name:NSWindowDidChangeBackingPropertiesNotification
                                                 object:p];
        if (!_cfg.hidden) [p orderFrontRegardless];
    } else {
        NSRect old = self.panel.frame;
        NSRect r = NSMakeRect(NSMidX(old) - size.width / 2, NSMinY(old), size.width, size.height);
        [self.panel setFrame:r display:NO];
    }
    self.charView.frame = (NSRect){NSZeroPoint, size};
    self.charView.layer.contentsScale = scale;
    [self showFrame];
}

- (size_t)currentFrame {
    size_t f = tx_engine_frame(_engine);
    return f < self.images.count ? f : 0;
}

- (void)showFrame {
    if (!self.images.count) return;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    self.charView.layer.contents = self.images[[self currentFrame]];
    [CATransaction commit];
    if (self.settings && !self.previewPlaying) self.preview.needsDisplay = YES;
}

- (BOOL)isTransparentAt:(NSPoint)p {
    if (!self.frames) return YES;
    // 뷰 좌표(아래가 0, 점) → 픽셀 좌표(위가 0)
    uint32_t x = (uint32_t)(p.x * self.charScale);
    uint32_t y = (uint32_t)((self.charView.bounds.size.height - p.y) * self.charScale);
    return tx_anim_alpha(self.frames->anim, [self currentFrame], x, y) == 0;
}

/// 다른 배율 화면으로 옮겨졌을 때 그 화면에 맞게 다시 그린다.
- (void)backingChanged:(NSNotification *)n {
    CGFloat scale = self.panel.backingScaleFactor;
    if (scale != self.charScale) [self rerenderWithScale:scale];
}

- (void)rerenderWithScale:(CGFloat)scale {
    NSData *data = [NSData dataWithContentsOfFile:self.charPath];
    if (!data) return;
    uint32_t w, h;
    tx_display_size(_info.width, _info.height, _cfg.scale_percent, scale, &w, &h);
    if (self.frames && w == tx_anim_width(self.frames->anim) && h == tx_anim_height(self.frames->anim) &&
        scale == self.charScale)
        return;
    TxAnim *a = tx_image_render(data.bytes, data.length, w, h);
    if (a) [self installAnim:a scale:scale firstTime:NO];
}

- (void)screensChanged:(NSNotification *)n {
    if (self.panel && ![self isOnScreen:self.panel.frame]) [self resetPosition];
}

- (void)savePosition {
    if (!self.panel) return;
    NSPoint o = self.panel.frame.origin;
    _cfg.has_position = true;
    _cfg.pos_x = (int32_t)lround(o.x);
    _cfg.pos_y = (int32_t)lround(o.y);
    [self saveConfig];
}

- (void)resetPosition {
    if (!self.panel) return;
    [self.panel setFrameOrigin:[self defaultOriginFor:self.panel.frame.size]];
    [self savePosition];
}

- (void)charMouseDown {
    _dragging = !_cfg.locked;
    if (!_dragging) return;
    NSPoint m = NSEvent.mouseLocation;
    NSPoint o = self.panel.frame.origin;
    _dragOffset = NSMakePoint(m.x - o.x, m.y - o.y);
}

- (void)charMouseDragged {
    if (!_dragging) return;
    NSPoint m = NSEvent.mouseLocation;
    [self.panel setFrameOrigin:NSMakePoint(m.x - _dragOffset.x, m.y - _dragOffset.y)];
}

- (void)charMouseUp {
    if (_dragging) [self savePosition];
    _dragging = NO;
}

// ---- 타이핑 반응 · 애니메이션 ----

- (void)onTyped {
    if (_cfg.paused || _cfg.hidden || !self.panel) return;
    if (tx_engine_key(_engine, nowSeconds())) [self showFrame];
    [self schedule];
    if (self.settings) {
        [self refreshMeter];
        [self startMeter];
    }
}

/// 마우스 왼쪽 · 오른쪽 누름 (전역 좌표, 왼쪽 위가 0). 캐릭터를 클릭한 것이면 세지 않는다.
- (void)onClickedAt:(CGPoint)p {
    if (!_cfg.mouse_clicks) return;
    if (self.panel && !_cfg.hidden) {
        CGFloat top = NSScreen.screens.count ? NSScreen.screens[0].frame.size.height : 0;
        NSPoint pt = NSMakePoint(p.x, top - p.y); // Cocoa 좌표 (아래가 0)
        NSRect f = self.panel.frame;
        if (NSPointInRect(pt, f) && ![self isTransparentAt:NSMakePoint(pt.x - f.origin.x, pt.y - f.origin.y)]) return;
    }
    [self onTyped];
}

/// 마우스 클릭 탭을 설정(켬 · 일시정지)에 맞춘다. 권한이 아직 없으면 만들지 못하고, 허용되면 다시 불린다.
- (void)updateMouseTap {
    BOOL want = _cfg.mouse_clicks && !_cfg.paused;
    if (want && !g_mtap) {
        g_mtap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionListenOnly,
                                  CGEventMaskBit(kCGEventLeftMouseDown) | CGEventMaskBit(kCGEventRightMouseDown),
                                  mouseTapCallback, NULL);
        if (!g_mtap) return;
        g_msrc = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, g_mtap, 0);
        CFRunLoopAddSource(CFRunLoopGetMain(), g_msrc, kCFRunLoopCommonModes);
        CGEventTapEnable(g_mtap, true);
    } else if (!want && g_mtap) {
        CGEventTapEnable(g_mtap, false);
        if (g_msrc) {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), g_msrc, kCFRunLoopCommonModes);
            CFRelease(g_msrc);
            g_msrc = NULL;
        }
        CFMachPortInvalidate(g_mtap);
        CFRelease(g_mtap);
        g_mtap = NULL;
    }
}

- (void)schedule {
    [self.animTimer invalidate];
    self.animTimer = nil;
    double at = tx_engine_next_deadline(_engine);
    if (at < 0) return; // 대기 중: 타이머 없음
    double wait = MAX(0.001, at - nowSeconds());
    __weak TXApp *weak = self;
    NSTimer *t = [NSTimer timerWithTimeInterval:wait
                                        repeats:NO
                                          block:^(NSTimer *timer) {
                                            [weak onAnimTimer];
                                          }];
    [NSRunLoop.mainRunLoop addTimer:t forMode:NSRunLoopCommonModes];
    self.animTimer = t;
}

- (void)onAnimTimer {
    self.animTimer = nil;
    if (tx_engine_timer(_engine, nowSeconds())) [self showFrame];
    [self schedule];
}

- (void)stopAnimation {
    if (tx_engine_stop(_engine)) [self showFrame];
    [self.animTimer invalidate];
    self.animTimer = nil;
}

// ---- 입력 모니터링 권한 ----

- (BOOL)startTap {
    if (g_tap) {
        [self updateMouseTap];
        return YES;
    }
    g_tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionListenOnly,
                             CGEventMaskBit(kCGEventKeyDown), tapCallback, NULL);
    if (!g_tap) return NO;
    CFRunLoopSourceRef src = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, g_tap, 0);
    CFRunLoopAddSource(CFRunLoopGetMain(), src, kCFRunLoopCommonModes);
    CFRelease(src);
    CGEventTapEnable(g_tap, !_cfg.paused);
    [self updateMouseTap];
    return YES;
}

/// 키 감지를 시작한다. 권한이 없으면 안내 창을 띄우고, 허용될 때까지 조용히 다시 시도한다.
- (void)ensureInputPermission {
    if ([self startTap]) {
        [self closePermissionWindow];
        return;
    }
    [self showPermissionWindow];
    if (!self.permTimer) {
        __weak TXApp *weak = self;
        __block int grantedButFailing = 0;
        self.permTimer = [NSTimer scheduledTimerWithTimeInterval:1.5
                                                         repeats:YES
                                                           block:^(NSTimer *t) {
                                                             if ([weak startTap]) {
                                                                 [weak closePermissionWindow];
                                                                 [weak refreshSettings];
                                                             } else if (CGPreflightListenEventAccess() &&
                                                                        ++grantedButFailing == 3) {
                                                                 // 허용됐는데도 감지를 시작할 수 없음: 다시 실행해야
                                                                 // 적용되는 macOS 가 있다
                                                                 [weak offerRelaunch];
                                                             }
                                                           }];
    }
}

- (void)offerRelaunch {
    NSInteger pick = ask(NSAlertStyleInformational, @"권한을 적용하려면 texter를 다시 실행해야 해요.",
                         @"입력 모니터링은 허용됐지만, 이 Mac에서는 다시 실행해야 적용돼요.",
                         @[ @"다시 실행", @"나중에" ]);
    if (pick != 0) return;
    // 지금 실행 중인 texter 가 끝난 뒤에 새로 연다 (중복 실행 방지에 걸리지 않게)
    NSTask *t = [NSTask new];
    t.executableURL = [NSURL fileURLWithPath:@"/bin/sh"];
    // 경로는 셸 문장에 끼워 넣지 않고 별도 인자("$1")로 넘긴다 (경로에 특수문자가 있어도 안전)
    t.arguments = @[ @"-c", @"sleep 1; exec /usr/bin/open \"$1\"", @"sh", NSBundle.mainBundle.bundlePath ];
    [t launchAndReturnError:nil];
    [NSApp terminate:nil];
}

- (void)openPrivacySettings:(id)sender {
    CGRequestListenEventAccess(); // 목록에 texter 가 나타나게 한다
    NSURL *url =
        [NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"];
    [NSWorkspace.sharedWorkspace openURL:url];
}

- (void)closePermissionWindow {
    [self.permTimer invalidate];
    self.permTimer = nil;
    [self.permWindow orderOut:nil];
    self.permWindow = nil;
}

- (void)permissionLater:(id)sender {
    // 창만 닫고, 허용될 때까지 조용히 다시 시도한다
    [self.permWindow orderOut:nil];
    self.permWindow = nil;
}

static NSTextField *label(NSString *text, CGFloat size, NSFontWeight weight, uint32_t color) {
    NSTextField *l = [NSTextField wrappingLabelWithString:text];
    l.font = [NSFont systemFontOfSize:size weight:weight];
    l.textColor = RGB(color);
    l.selectable = NO;
    return l;
}

- (void)showPermissionWindow {
    if (self.permWindow) {
        [self.permWindow makeKeyAndOrderFront:nil];
        return;
    }
    NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 520, 372)
                                              styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable
                                                backing:NSBackingStoreBuffered
                                                  defer:NO];
    w.title = @"texter";
    w.releasedWhenClosed = NO;
    NSView *v = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 520, 372)];
    w.contentView = v;
    v.wantsLayer = YES;
    v.layer.backgroundColor = RGB(C_WINDOW).CGColor;

    NSImageView *icon = [NSImageView imageViewWithImage:iconImage(56, NO)];
    icon.frame = NSMakeRect(32, 372 - 24 - 56, 56, 56);
    [v addSubview:icon];
    NSTextField *title = label(@"키보드 입력에 반응하려면 권한이 필요해요", 17, NSFontWeightBold, C_TEXT);
    title.frame = NSMakeRect(104, 372 - 24 - 24, 390, 24);
    [v addSubview:title];
    NSTextField *body = label(@"texter가 다른 앱에서 치는 키를 알아채려면 macOS의 \"입력 모니터링\" 권한을 한 번 "
                              @"허용해야 해요.",
                              13, NSFontWeightRegular, 0x3A3A3C);
    body.frame = NSMakeRect(104, 372 - 52 - 40, 390, 40);
    [v addSubview:body];

    NSView *steps = [[NSView alloc] initWithFrame:NSMakeRect(32, 372 - 112 - 96, 456, 96)];
    steps.wantsLayer = YES;
    steps.layer.backgroundColor = NSColor.whiteColor.CGColor;
    steps.layer.cornerRadius = 10;
    steps.layer.borderWidth = 1;
    steps.layer.borderColor = RGB(C_BORDER).CGColor;
    NSTextField *st = label(@"1.  아래 \"시스템 설정 열기\"를 눌러요.\n"
                            @"2.  개인정보 보호 및 보안 → 입력 모니터링 목록에서 texter를 켜요.\n"
                            @"3.  암호를 입력하면 끝이에요. 허용되면 이 창이 저절로 닫혀요.",
                            13, NSFontWeightRegular, C_TEXT);
    st.frame = NSMakeRect(14, 10, 428, 76);
    [steps addSubview:st];
    [v addSubview:steps];

    NSView *note = [[NSView alloc] initWithFrame:NSMakeRect(32, 372 - 220 - 64, 456, 64)];
    note.wantsLayer = YES;
    note.layer.backgroundColor = RGB(C_BANNER).CGColor;
    note.layer.cornerRadius = 10;
    NSTextField *nt = label(@"어떤 키를 눌렀는지는 저장하거나 전송하지 않아요. 눌렸다는 사실과 시각만 잠깐 쓰고 "
                            @"버려요. texter는 인터넷에 연결하지 않아요.",
                            12, NSFontWeightRegular, 0x1D3A5F);
    nt.frame = NSMakeRect(14, 8, 428, 48);
    [note addSubview:nt];
    [v addSubview:note];

    NSTextField *status = label(@"● 아직 허용되지 않았어요 · 허용할 때까지 캐릭터는 멈춰 있어요", 12,
                                NSFontWeightRegular, C_MUTED);
    status.frame = NSMakeRect(32, 372 - 296 - 18, 456, 18);
    [v addSubview:status];

    NSButton *later = [NSButton buttonWithTitle:@"나중에" target:self action:@selector(permissionLater:)];
    later.frame = NSMakeRect(520 - 32 - 140 - 10 - 90, 20, 90, 30);
    [v addSubview:later];
    NSButton *open = [NSButton buttonWithTitle:@"시스템 설정 열기"
                                        target:self
                                        action:@selector(openPrivacySettings:)];
    open.keyEquivalent = @"\r";
    open.frame = NSMakeRect(520 - 32 - 140, 20, 140, 30);
    [v addSubview:open];

    [w center];
    self.permWindow = w;
    [NSApp activateIgnoringOtherApps:YES];
    [w makeKeyAndOrderFront:nil];
}

// ---- 메뉴 ----

- (void)menuNeedsUpdate:(NSMenu *)menu {
    [self fillMenu:menu header:YES];
}

- (NSMenu *)buildMenu:(BOOL)header {
    NSMenu *m = [NSMenu new];
    [self fillMenu:m header:header];
    return m;
}

- (void)fillMenu:(NSMenu *)m header:(BOOL)header {
    [m removeAllItems];
    if (header) {
        NSMenuItem *t = [m addItemWithTitle:(_cfg.paused ? @"texter · 일시정지됨" : @"texter · 실행 중")
                                     action:nil
                              keyEquivalent:@""];
        t.enabled = NO;
    }
    [m addItemWithTitle:@"설정…" action:@selector(openSettings:) keyEquivalent:@","].target = self;
    NSMenuItem *pause = [m addItemWithTitle:@"반응 일시정지" action:@selector(togglePause:) keyEquivalent:@""];
    pause.target = self;
    pause.state = _cfg.paused ? NSControlStateValueOn : NSControlStateValueOff;
    NSMenuItem *lock = [m addItemWithTitle:@"위치 잠금" action:@selector(toggleLock:) keyEquivalent:@""];
    lock.target = self;
    lock.state = _cfg.locked ? NSControlStateValueOn : NSControlStateValueOff;
    NSMenuItem *hide = [m addItemWithTitle:(_cfg.hidden ? @"캐릭터 보이기" : @"캐릭터 숨기기")
                                    action:(self.panel ? @selector(toggleHidden:) : nil)
                             keyEquivalent:@""];
    hide.target = self;
    [m addItem:NSMenuItem.separatorItem];
    [m addItemWithTitle:@"texter 종료" action:@selector(terminate:) keyEquivalent:@"q"].target = NSApp;
}

- (void)setPaused:(BOOL)on {
    _cfg.paused = on;
    if (g_tap) CGEventTapEnable(g_tap, !on);
    if (g_tap) [self updateMouseTap];
    if (on) [self stopAnimation];
    [self saveConfig];
    [self refreshSettings];
}

- (void)togglePause:(id)sender {
    [self setPaused:!_cfg.paused];
}

- (void)toggleLock:(id)sender {
    _cfg.locked = !_cfg.locked;
    [self saveConfig];
    [self refreshSettings];
}

- (void)toggleHidden:(id)sender {
    _cfg.hidden = !_cfg.hidden;
    if (_cfg.hidden) {
        [self stopAnimation];
        [self.panel orderOut:nil];
    } else {
        [self.panel orderFrontRegardless];
    }
    [self saveConfig];
}

// ---- 로그인 시 자동 실행 (LaunchAgent) ----

- (NSString *)agentPath {
    return [NSHomeDirectory() stringByAppendingPathComponent:@"Library/LaunchAgents/com.siwol10.texter.plist"];
}

- (BOOL)writeAgent:(BOOL)on {
    NSString *path = [self agentPath];
    if (!on) {
        NSError *err;
        BOOL ok = [NSFileManager.defaultManager removeItemAtPath:path error:&err];
        return ok || err.code == NSFileNoSuchFileError;
    }
    [NSFileManager.defaultManager createDirectoryAtPath:path.stringByDeletingLastPathComponent
                            withIntermediateDirectories:YES
                                             attributes:nil
                                                  error:nil];
    NSDictionary *plist = @{
        @"Label" : kBundleId,
        @"ProgramArguments" : @[ @"/usr/bin/open", @"-a", NSBundle.mainBundle.bundlePath ],
        @"RunAtLoad" : @YES,
        @"ProcessType" : @"Interactive",
    };
    return [plist writeToURL:[NSURL fileURLWithPath:path] error:nil];
}

// ---- 새 캐릭터 불러오기 (경고 포함) ----

- (void)pickFile {
    if (self.loading) return;
    NSOpenPanel *p = [NSOpenPanel openPanel];
    p.title = @"캐릭터 파일 선택";
    NSMutableArray *types = [NSMutableArray array];
    for (NSString *ext in @[ @"gif", @"png", @"apng", @"webp" ]) {
        UTType *t = [UTType typeWithFilenameExtension:ext];
        if (t) [types addObject:t];
    }
    p.allowedContentTypes = types;
    [NSApp activateIgnoringOtherApps:YES];
    if ([p runModal] != NSModalResponseOK || !p.URL) return;
    [self beginLoad:p.URL];
}

- (void)beginLoad:(NSURL *)url {
    self.loading = YES;
    [self refreshSettings];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      NSData *data = [NSData dataWithContentsOfURL:url];
      TxInfo info = {0};
      char err[256] = {0};
      int32_t r = data ? tx_image_probe(data.bytes, data.length, &info, err, sizeof err) : 2;
      NSString *msg = data ? @(err) : @"파일을 읽을 수 없어요.";
      dispatch_async(dispatch_get_main_queue(), ^{
        [self onProbed:url data:data info:info result:r error:msg];
      });
    });
}

- (void)cancelLoad {
    self.loading = NO;
    [self refreshSettings];
}

- (void)onProbed:(NSURL *)url data:(NSData *)data info:(TxInfo)info result:(int32_t)r error:(NSString *)msg {
    if (r != 0) {
        // ④ 열 수 없는 파일
        [self cancelLoad];
        NSString *text = [NSString
            stringWithFormat:@"지원하지 않는 형식이거나 손상된 파일이에요. GIF · APNG · 애니메이션 WebP를 골라 "
                             @"주세요. 지금 캐릭터는 그대로 유지돼요.\n\n(%@)",
                             msg];
        if (ask(NSAlertStyleCritical, @"이 파일을 열 수 없어요.", text, @[ @"다른 파일 선택…", @"닫기" ]) == 0)
            [self pickFile];
        return;
    }
    // ② 움직이지 않는 이미지
    if (info.frames == 1) {
        NSInteger pick = ask(NSAlertStyleWarning, @"프레임이 하나뿐인 이미지예요.",
                             @"이대로 쓰면 타이핑해도 캐릭터가 움직이지 않아요.",
                             @[ @"다른 파일 선택…", @"그대로 사용" ]);
        if (pick == 0) {
            [self cancelLoad];
            [self pickFile];
            return;
        }
    }
    // ③ 메모리를 많이 쓰는 파일
    uint32_t scale = tx_initial_scale(info.width, info.height);
    uint64_t warn = tx_warn_bytes();
    if (tx_info_bytes_at(&info, scale) > warn) {
        double lim[6];
        tx_limits(lim);
        uint32_t reduced = (uint32_t)lim[4];
        for (uint32_t s = scale; s >= (uint32_t)lim[4]; s--) {
            if (tx_info_bytes_at(&info, s) <= warn) {
                reduced = s;
                break;
            }
        }
        uint32_t pw, ph;
        tx_display_size(info.width, info.height, reduced, 1.0, &pw, &ph);
        uint32_t longSide = MAX(pw, ph);
        double mb = tx_info_bytes_at(&info, scale) / 1048576.0, mb2 = tx_info_bytes_at(&info, reduced) / 1048576.0;
        NSString *text = [NSString
            stringWithFormat:@"%u×%u · %zu프레임 · 약 %.0fMB가 필요해요.\n표시 크기를 %upx로 줄이면 약 %.0fMB로 "
                             @"줄어요.",
                             info.width, info.height, info.frames, mb, longSide, mb2];
        NSInteger pick = ask(NSAlertStyleWarning, @"메모리를 많이 쓰는 파일이에요", text, @[
            [NSString stringWithFormat:@"%upx로 줄여서 사용 (권장)", longSide], @"그대로 사용", @"취소"
        ]);
        if (pick == 0)
            scale = reduced;
        else if (pick != 1) {
            [self cancelLoad];
            return;
        }
    }
    CGFloat backing = self.panel ? self.panel.backingScaleFactor : self.primaryScreen.backingScaleFactor;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      uint32_t w, h;
      tx_display_size(info.width, info.height, scale, backing, &w, &h);
      TxAnim *a = tx_image_render(data.bytes, data.length, w, h);
      dispatch_async(dispatch_get_main_queue(), ^{
        [self onRendered:a url:url data:data info:info scale:scale backing:backing];
      });
    });
}

- (void)onRendered:(TxAnim *)a
               url:(NSURL *)url
              data:(NSData *)data
              info:(TxInfo)info
             scale:(uint32_t)scale
           backing:(CGFloat)backing {
    self.loading = NO;
    char name[256] = {0};
    if (!a || !tx_install_character(self.cfgDir.fileSystemRepresentation, data.bytes, data.length, info.format, name,
                                    sizeof name)) {
        if (a) tx_anim_free(a);
        [self refreshSettings];
        ask(NSAlertStyleCritical, @"캐릭터를 불러올 수 없어요.", @"다른 파일로 다시 시도해 주세요.", @[ @"확인" ]);
        return;
    }
    strlcpy(_cfg.character, name, sizeof _cfg.character);
    strlcpy(_cfg.character_name, url.lastPathComponent.UTF8String ?: "", sizeof _cfg.character_name);
    _cfg.scale_percent = scale;
    _info = info;
    self.charPath = [self.cfgDir stringByAppendingPathComponent:@(name)];
    BOOL first = self.panel == nil;
    [self installAnim:a scale:backing firstTime:YES];
    [self savePosition];
    [self saveConfig];
    [self refreshSettings];
    if (first) [self ensureInputPermission];
}

// ============================================================================
// 설정 창
// ============================================================================

- (void)openSettings:(id)sender {
    [self showSettings:NO];
}

- (NSTextField *)addLabel:(NSString *)text
                       to:(NSView *)v
                    frame:(NSRect)f
                     size:(CGFloat)size
                   weight:(NSFontWeight)w
                    color:(uint32_t)color
                    align:(NSTextAlignment)align {
    NSTextField *l = label(text, size, w, color);
    l.alignment = align;
    l.frame = f;
    [v addSubview:l];
    return l;
}

- (NSButton *)addButton:(NSString *)title to:(NSView *)v frame:(NSRect)f action:(SEL)action {
    NSButton *b = [NSButton buttonWithTitle:title target:self action:action];
    b.frame = f;
    [v addSubview:b];
    return b;
}

- (NSSwitch *)addSwitchTo:(NSView *)v frame:(NSRect)f action:(SEL)action {
    NSSwitch *s = [[NSSwitch alloc] initWithFrame:f];
    s.target = self;
    s.action = action;
    [v addSubview:s];
    return s;
}

- (NSTextField *)addField:(NSView *)v frame:(NSRect)f placeholder:(NSString *)ph {
    NSTextField *t = [NSTextField textFieldWithString:@""];
    t.placeholderString = ph;
    t.frame = f;
    t.delegate = self;
    [v addSubview:t];
    return t;
}

- (void)showSettings:(BOOL)firstRun {
    if (self.settings) {
        [NSApp activateIgnoringOtherApps:YES];
        [self.settings makeKeyAndOrderFront:nil];
        return;
    }
    CGFloat oy = firstRun ? 64 : 0;
    NSRect content = NSMakeRect(0, 0, 760, 738 + oy);
    TXSettingsWindow *w = [[TXSettingsWindow alloc]
        initWithContentRect:content
                  styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskMiniaturizable
                    backing:NSBackingStoreBuffered
                      defer:NO];
    w.title = @"texter 설정";
    w.releasedWhenClosed = NO;
    w.delegate = self;
    TXFlippedView *v = [[TXFlippedView alloc] initWithFrame:content];
    v.oy = oy;
    w.contentView = v;

    if (firstRun) {
        [self addLabel:@"texter에 오신 걸 환영해요. 처음 실행하면 이 창이 자동으로 열려요. 캐릭터를 고르기 전까지는 "
                       @"화면에 아무것도 뜨지 않아요."
                    to:v
                 frame:NSMakeRect(40, 18, 680, 36)
                  size:12
                weight:NSFontWeightRegular
                 color:0x0B3A6E
                 align:NSTextAlignmentLeft];
    }
    // 왼쪽: 캐릭터
    self.preview = [[TXPreviewView alloc] initWithFrame:NSMakeRect(34, 52 + oy, 272, 176)];
    [v addSubview:self.preview];
    self.nameLabel = [self addLabel:@"" to:v frame:NSMakeRect(34, 240 + oy, 180, 18) size:13 weight:NSFontWeightSemibold color:C_TEXT align:NSTextAlignmentLeft];
    self.nameLabel.maximumNumberOfLines = 1;
    self.nameLabel.lineBreakMode = NSLineBreakByTruncatingMiddle;
    self.infoLabel = [self addLabel:@"" to:v frame:NSMakeRect(34, 258 + oy, 180, 16) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.previewButton = [self addButton:@"미리보기" to:v frame:NSMakeRect(220, 242 + oy, 88, 30) action:@selector(togglePreview:)];
    self.fileButton = [self addButton:@"파일 변경…" to:v frame:NSMakeRect(30, 282 + oy, 280, 32) action:@selector(changeFile:)];
    self.fileButton.keyEquivalent = @"";
    self.fileButton.bezelColor = NSColor.controlAccentColor;
    [self addLabel:@"GIF · APNG · 애니메이션 WebP. 첫 프레임이 멈춰 있을 때의 모습이 돼요." to:v frame:NSMakeRect(34, 322 + oy, 272, 34) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];

    // 왼쪽: 표시
    double lim[6];
    tx_limits(lim);
    [self addLabel:@"크기" to:v frame:NSMakeRect(34, 432 + oy, 120, 18) size:13 weight:NSFontWeightRegular color:C_TEXT align:NSTextAlignmentLeft];
    self.scaleValue = [self addLabel:@"" to:v frame:NSMakeRect(156, 432 + oy, 150, 18) size:12 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentRight];
    self.scaleSlider = [NSSlider sliderWithValue:100 minValue:lim[4] maxValue:lim[5] target:self action:@selector(scaleChanged:)];
    self.scaleSlider.frame = NSMakeRect(32, 452 + oy, 276, 24);
    self.scaleSlider.continuous = YES;
    [v addSubview:self.scaleSlider];
    [self addLabel:@"위치 잠금" to:v frame:NSMakeRect(34, 494 + oy, 180, 18) size:13 weight:NSFontWeightRegular color:C_TEXT align:NSTextAlignmentLeft];
    [self addLabel:@"켜면 드래그해도 옮겨지지 않아요" to:v frame:NSMakeRect(34, 512 + oy, 200, 16) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.lockSwitch = [self addSwitchTo:v frame:NSMakeRect(262, 496 + oy, 44, 24) action:@selector(lockChanged:)];
    [self addLabel:@"캐릭터를 화면 오른쪽 아래로 옮겨요" to:v frame:NSMakeRect(34, 546 + oy, 170, 30) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.resetPosButton = [self addButton:@"위치 초기화" to:v frame:NSMakeRect(204, 544 + oy, 104, 30) action:@selector(resetPositionClicked:)];

    // 오른쪽: 반응 속도 (맨 위: 마우스 클릭 반응)
    [self addLabel:@"마우스 클릭에도 반응" to:v frame:NSMakeRect(350, 54 + oy, 260, 18) size:13 weight:NSFontWeightRegular color:C_TEXT align:NSTextAlignmentLeft];
    [self addLabel:@"왼쪽 · 오른쪽 클릭도 타이핑처럼 세요" to:v frame:NSMakeRect(350, 72 + oy, 300, 16) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.mouseSwitch = [self addSwitchTo:v frame:NSMakeRect(680, 58 + oy, 44, 24) action:@selector(mouseChanged:)];
    [self addLabel:@"기준 속도" to:v frame:NSMakeRect(350, 110 + oy, 120, 18) size:13 weight:NSFontWeightRegular color:C_TEXT align:NSTextAlignmentLeft];
    self.baseValue = [self addLabel:@"" to:v frame:NSMakeRect(470, 110 + oy, 254, 18) size:12 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentRight];
    self.baseSlider = [NSSlider sliderWithValue:2.5 minValue:2 maxValue:10 target:self action:@selector(baseChanged:)];
    self.baseSlider.frame = NSMakeRect(348, 130 + oy, 378, 24);
    self.baseSlider.continuous = YES;
    [v addSubview:self.baseSlider];
    [self addLabel:@"이 속도로 칠 때 원래 속도로 움직여요. 낮출수록 천천히 쳐도 빨리 움직여요." to:v frame:NSMakeRect(350, 162 + oy, 374, 34) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.testLabel = [self addLabel:@"여기에 타이핑해서 확인해 보세요" to:v frame:NSMakeRect(364, 214 + oy, 348, 18) size:13 weight:NSFontWeightSemibold color:C_TEXT align:NSTextAlignmentLeft];
    self.testField = [self addField:v frame:NSMakeRect(364, 236 + oy, 348, 24) placeholder:@"아무 글자나 입력"];
    self.chip = [[TXChipView alloc] initWithFrame:NSMakeRect(364, 270 + oy, 60, 20)];
    [v addSubview:self.chip];
    self.rateLabel = [self addLabel:@"" to:v frame:NSMakeRect(432, 272 + oy, 160, 16) size:11 weight:NSFontWeightRegular color:0x3A3A3C align:NSTextAlignmentLeft];
    self.multLabel = [self addLabel:@"" to:v frame:NSMakeRect(592, 272 + oy, 120, 16) size:11 weight:NSFontWeightSemibold color:C_TEXT align:NSTextAlignmentRight];
    self.bar = [[NSProgressIndicator alloc] initWithFrame:NSMakeRect(364, 296 + oy, 348, 8)];
    self.bar.style = NSProgressIndicatorStyleBar;
    self.bar.indeterminate = NO;
    self.bar.minValue = 0;
    self.bar.maxValue = 1000;
    [v addSubview:self.bar];
    self.minLabel = [self addLabel:@"" to:v frame:NSMakeRect(364, 308 + oy, 100, 14) size:10 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.maxLabel = [self addLabel:@"" to:v frame:NSMakeRect(612, 308 + oy, 100, 14) size:10 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentRight];
    [self addLabel:@"입력이 0.6초 멈추면, 한 바퀴를 마저 돌고 첫 프레임에서 멈춰요." to:v frame:NSMakeRect(364, 326 + oy, 348, 30) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.advButton = [self addButton:@"고급 설정 ▾" to:v frame:NSMakeRect(346, 368 + oy, 130, 28) action:@selector(toggleAdvanced:)];
    self.advButton.bordered = NO;
    self.advButton.contentTintColor = NSColor.linkColor;
    self.minCap = [self addLabel:[NSString stringWithFormat:@"가장 느릴 때 (%@~%@배)", fmtNum(lim[0]), fmtNum(lim[1])] to:v frame:NSMakeRect(350, 402 + oy, 176, 16) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.minField = [self addField:v frame:NSMakeRect(350, 420 + oy, 176, 24) placeholder:@""];
    self.maxCap = [self addLabel:[NSString stringWithFormat:@"가장 빠를 때 (%@~%@배)", fmtNum(lim[2]), fmtNum(lim[3])] to:v frame:NSMakeRect(546, 402 + oy, 176, 16) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.maxField = [self addField:v frame:NSMakeRect(546, 420 + oy, 176, 24) placeholder:@""];

    // 오른쪽: 일반
    [self addLabel:@"로그인 시 자동 실행" to:v frame:NSMakeRect(350, 528 + oy, 260, 18) size:13 weight:NSFontWeightRegular color:C_TEXT align:NSTextAlignmentLeft];
    self.autoSwitch = [self addSwitchTo:v frame:NSMakeRect(680, 524 + oy, 44, 24) action:@selector(autostartChanged:)];
    [self addLabel:@"반응 일시정지" to:v frame:NSMakeRect(350, 570 + oy, 260, 18) size:13 weight:NSFontWeightRegular color:C_TEXT align:NSTextAlignmentLeft];
    [self addLabel:@"켜면 입력해도 캐릭터가 움직이지 않아요" to:v frame:NSMakeRect(350, 588 + oy, 300, 16) size:11 weight:NSFontWeightRegular color:C_MUTED align:NSTextAlignmentLeft];
    self.pauseSwitch = [self addSwitchTo:v frame:NSMakeRect(680, 574 + oy, 44, 24) action:@selector(pauseChanged:)];
    [self addLabel:@"입력 모니터링 권한" to:v frame:NSMakeRect(350, 636 + oy, 160, 18) size:13 weight:NSFontWeightRegular color:C_TEXT align:NSTextAlignmentLeft];
    self.permStatus = [self addLabel:@"" to:v frame:NSMakeRect(500, 636 + oy, 224, 18) size:12 weight:NSFontWeightSemibold color:0x1E7B34 align:NSTextAlignmentRight];
    self.permButton = [self addButton:@"시스템 설정 열기" to:v frame:NSMakeRect(584, 630 + oy, 140, 30) action:@selector(openPrivacySettings:)];

    // 아래: 바닥글
    [self addLabel:[NSString stringWithFormat:@"변경 사항은 바로 저장돼요 · texter %@ ·",
                                              [NSBundle.mainBundle objectForInfoDictionaryKey:@"CFBundleShortVersionString"] ?: @"개발"]
                to:v
             frame:NSMakeRect(20, 706 + oy, 300, 16)
              size:11
            weight:NSFontWeightRegular
             color:C_MUTED
             align:NSTextAlignmentLeft];
    NSButton *gh = [self addButton:@"GitHub" to:v frame:NSMakeRect(316, 702 + oy, 60, 22) action:@selector(openGitHub:)];
    gh.bordered = NO;
    gh.contentTintColor = NSColor.linkColor;
    gh.font = [NSFont systemFontOfSize:11];
    [self addButton:@"기본값으로 되돌리기" to:v frame:NSMakeRect(572, 698 + oy, 168, 30) action:@selector(resetDefaults:)];

    // 위치: 기억한 곳(화면 안이면), 아니면 가운데
    if (_cfg.has_settings_position &&
        [self isOnScreen:NSMakeRect(_cfg.settings_x, _cfg.settings_y, 200, 100)]) {
        [w setFrameOrigin:NSMakePoint(_cfg.settings_x, _cfg.settings_y)];
    } else {
        [w center];
    }
    self.settings = w;
    self.advOpen = NO;
    [self setAdvancedVisible:NO];
    [self refreshSettings];
    [NSApp activateIgnoringOtherApps:YES];
    [w makeKeyAndOrderFront:nil];
}

- (void)windowWillClose:(NSNotification *)n {
    if (n.object != self.settings) return;
    NSPoint o = self.settings.frame.origin;
    _cfg.has_settings_position = true;
    _cfg.settings_x = (int32_t)lround(o.x);
    _cfg.settings_y = (int32_t)lround(o.y);
    [self saveConfig];
    [self.meterTimer invalidate];
    [self.scaleTimer invalidate];
    [self.previewTimer invalidate];
    self.meterTimer = self.scaleTimer = self.previewTimer = nil;
    self.previewPlaying = NO;
    self.preview = nil;
    self.nameLabel = self.infoLabel = self.scaleValue = self.baseValue = self.rateLabel = self.multLabel = nil;
    self.minLabel = self.maxLabel = self.minCap = self.maxCap = self.permStatus = nil;
    self.previewButton = self.fileButton = self.resetPosButton = self.advButton = self.permButton = nil;
    self.scaleSlider = self.baseSlider = nil;
    self.lockSwitch = self.autoSwitch = self.pauseSwitch = nil;
    self.testField = self.minField = self.maxField = nil;
    self.chip = nil;
    self.bar = nil;
    // 창은 다음 이벤트 루프에서 놓는다 (닫는 중에 해제하지 않도록)
    dispatch_async(dispatch_get_main_queue(), ^{
      self.settings = nil;
    });
}

- (void)setAdvancedVisible:(BOOL)on {
    self.minCap.hidden = self.minField.hidden = self.maxCap.hidden = self.maxField.hidden = !on;
    self.advButton.title = on ? @"고급 설정 ▴" : @"고급 설정 ▾";
}

/// 모든 컨트롤을 지금 상태에 맞춘다.
- (void)refreshSettings {
    if (!self.settings) return;
    BOOL has = self.panel != nil;
    self.nameLabel.hidden = self.infoLabel.hidden = self.previewButton.hidden = !has;
    self.fileButton.title = has ? @"파일 변경…" : @"파일 선택…";
    self.fileButton.enabled = !self.loading;
    if (has) {
        self.nameLabel.stringValue = _cfg.character_name[0] ? @(_cfg.character_name) : @"캐릭터";
        double mb = tx_anim_bytes(self.frames->anim) / 1048576.0;
        self.infoLabel.stringValue = [NSString
            stringWithFormat:@"%u×%u · %zu프레임 · 약 %@MB", _info.width, _info.height, _info.frames, fmtNum(mb)];
    }
    self.previewButton.title = self.previewPlaying ? @"정지" : @"미리보기";
    self.preview.needsDisplay = YES;

    uint32_t pw = 0, ph = 0;
    if (has) tx_display_size(_info.width, _info.height, _cfg.scale_percent, 1.0, &pw, &ph);
    self.scaleValue.stringValue = has ? [NSString stringWithFormat:@"%u%% · %upt", _cfg.scale_percent, pw]
                                      : [NSString stringWithFormat:@"%u%%", _cfg.scale_percent];
    self.scaleSlider.doubleValue = _cfg.scale_percent;
    self.scaleSlider.enabled = has;
    self.resetPosButton.enabled = has;
    self.lockSwitch.state = _cfg.locked ? NSControlStateValueOn : NSControlStateValueOff;

    self.baseValue.stringValue =
        [NSString stringWithFormat:@"%@타/초 · 분당 약 %.0f타", fmtNum(_cfg.base_rate), _cfg.base_rate * 60];
    self.baseSlider.doubleValue = _cfg.base_rate;
    self.minLabel.stringValue = [NSString stringWithFormat:@"%@배", fmtNum(_cfg.min_mult)];
    self.maxLabel.stringValue = [NSString stringWithFormat:@"%@배", fmtNum(_cfg.max_mult)];
    NSResponder *fr = self.settings.firstResponder;
    BOOL editingMult = [fr isKindOfClass:NSTextView.class] &&
                       (((NSTextView *)fr).delegate == (id)self.minField ||
                        ((NSTextView *)fr).delegate == (id)self.maxField);
    if (!editingMult) [self refreshMultFields];

    self.autoSwitch.state = _cfg.autostart ? NSControlStateValueOn : NSControlStateValueOff;
    self.pauseSwitch.state = _cfg.paused ? NSControlStateValueOn : NSControlStateValueOff;
    self.mouseSwitch.state = _cfg.mouse_clicks ? NSControlStateValueOn : NSControlStateValueOff;
    self.testLabel.stringValue = _cfg.mouse_clicks ? @"여기에 타이핑하거나 클릭해서 확인해 보세요" : @"여기에 타이핑해서 확인해 보세요";
    BOOL granted = g_tap != NULL;
    self.permStatus.stringValue = granted ? @"● 허용됨" : @"";
    self.permButton.hidden = granted || !has;
    [self refreshMeter];
}

- (void)refreshMultFields {
    self.minField.stringValue = fmtNum(_cfg.min_mult);
    self.maxField.stringValue = fmtNum(_cfg.max_mult);
}

- (void)refreshMeter {
    if (!self.settings) return;
    double now = nowSeconds();
    int32_t phase = self.panel ? tx_engine_phase(_engine) : 0;
    NSString *labelText = _cfg.paused ? @"일시정지" : (phase == 1 ? @"재생" : phase == 2 ? @"마무리" : @"대기");
    self.chip.label = labelText;
    self.chip.needsDisplay = YES;
    self.rateLabel.stringValue = [NSString stringWithFormat:@"현재 %.1f타/초", tx_engine_rate(_engine, now)];
    double mult = tx_engine_mult(_engine, now);
    self.multLabel.stringValue = phase ? [NSString stringWithFormat:@"재생 %.2f배", mult] : @"재생 –배";
    double pos = phase ? (mult - _cfg.min_mult) / (_cfg.max_mult - _cfg.min_mult) * 1000 : 0;
    self.bar.doubleValue = MAX(0, MIN(1000, pos));
    if (phase == 0) {
        [self.meterTimer invalidate];
        self.meterTimer = nil;
    }
}

- (void)startMeter {
    if (self.meterTimer) return;
    __weak TXApp *weak = self;
    self.meterTimer = [NSTimer scheduledTimerWithTimeInterval:0.1
                                                      repeats:YES
                                                        block:^(NSTimer *t) {
                                                          [weak refreshMeter];
                                                        }];
}

- (void)drawPreviewIn:(NSRect)r {
    BOOL has = self.panel != nil && !self.loading;
    if (!has) {
        NSBezierPath *box = [NSBezierPath bezierPathWithRoundedRect:NSInsetRect(r, 1, 1) xRadius:8 yRadius:8];
        [RGB(0xFAFAFA) setFill];
        [box fill];
        CGFloat dash[2] = {4, 3};
        [box setLineDash:dash count:2 phase:0];
        [RGB(0xB9BEC4) setStroke];
        [box stroke];
        NSString *title = self.loading ? @"불러오는 중…" : @"아직 캐릭터가 없어요";
        NSDictionary *ta = @{
            NSFontAttributeName : [NSFont systemFontOfSize:14 weight:NSFontWeightSemibold],
            NSForegroundColorAttributeName : RGB(self.loading ? C_MUTED : C_TEXT)
        };
        NSSize ts = [title sizeWithAttributes:ta];
        [title drawAtPoint:NSMakePoint(NSMidX(r) - ts.width / 2, self.loading ? NSMidY(r) - ts.height / 2 : 64)
            withAttributes:ta];
        if (!self.loading) {
            NSMutableParagraphStyle *ps = [NSMutableParagraphStyle new];
            ps.alignment = NSTextAlignmentCenter;
            NSDictionary *ba = @{
                NSFontAttributeName : [NSFont systemFontOfSize:11],
                NSForegroundColorAttributeName : RGB(C_MUTED),
                NSParagraphStyleAttributeName : ps
            };
            [@"움직이는 이미지 파일을 하나 골라 주세요. 고르면 바로 화면에 나타나요."
                drawInRect:NSMakeRect(20, 90, r.size.width - 40, 40)
                withAttributes:ba];
        }
        return;
    }
    // 체크무늬 (투명 영역 표시)
    [NSColor.whiteColor setFill];
    NSRectFill(r);
    [RGB(0xEDEDED) setFill];
    for (int y = 0; y * 8 < r.size.height; y++)
        for (int x = (y % 2); x * 8 < r.size.width; x += 2) NSRectFill(NSMakeRect(x * 8, y * 8, 8, 8));
    size_t f = self.previewPlaying ? self.previewFrame % self.images.count : [self currentFrame];
    CGImageRef img = (__bridge CGImageRef)self.images[f];
    CGFloat iw = CGImageGetWidth(img) / self.charScale, ih = CGImageGetHeight(img) / self.charScale;
    CGFloat k = MIN(1.0, MIN((r.size.width - 16) / iw, (r.size.height - 16) / ih));
    NSRect dst = NSMakeRect(NSMidX(r) - iw * k / 2, NSMidY(r) - ih * k / 2, iw * k, ih * k);
    CGContextRef ctx = NSGraphicsContext.currentContext.CGContext;
    CGContextSaveGState(ctx);
    // 뒤집힌 뷰: 이미지를 바로 세워 그린다
    CGContextTranslateCTM(ctx, 0, NSMaxY(dst) + NSMinY(dst));
    CGContextScaleCTM(ctx, 1, -1);
    CGContextSetInterpolationQuality(ctx, kCGInterpolationHigh);
    CGContextDrawImage(ctx, NSRectToCGRect(dst), img);
    CGContextRestoreGState(ctx);
}

// ---- 설정 창 조작 ----

- (void)changeFile:(id)sender {
    [self pickFile];
}

- (void)togglePreview:(id)sender {
    self.previewPlaying = !self.previewPlaying;
    self.previewFrame = 0;
    [self.previewTimer invalidate];
    self.previewTimer = nil;
    if (self.previewPlaying) [self previewStep];
    [self refreshSettings];
}

- (void)previewStep {
    if (!self.previewPlaying || !self.images.count) return;
    self.previewFrame = (self.previewFrame + 1) % self.images.count;
    self.preview.needsDisplay = YES;
    uint32_t ms = tx_anim_delay_ms(self.frames->anim, self.previewFrame);
    double d = ms <= 10 ? 0.1 : ms / 1000.0;
    __weak TXApp *weak = self;
    self.previewTimer = [NSTimer scheduledTimerWithTimeInterval:MAX(0.016, d)
                                                        repeats:NO
                                                          block:^(NSTimer *t) {
                                                            [weak previewStep];
                                                          }];
}

- (void)scaleChanged:(NSSlider *)s {
    uint32_t pct = (uint32_t)(lround(s.doubleValue / 5.0) * 5);
    _cfg.scale_percent = pct;
    [self refreshSettings];
    // 다시 그리기는 잠깐 멈췄을 때 한 번만 (0.2초)
    [self.scaleTimer invalidate];
    __weak TXApp *weak = self;
    self.scaleTimer = [NSTimer scheduledTimerWithTimeInterval:0.2
                                                      repeats:NO
                                                        block:^(NSTimer *t) {
                                                          [weak applyScale];
                                                        }];
}

- (void)applyScale {
    self.scaleTimer = nil;
    if (self.panel) [self rerenderWithScale:self.charScale];
    [self savePosition];
    [self saveConfig];
    [self refreshSettings];
}

- (void)lockChanged:(NSSwitch *)s {
    _cfg.locked = s.state == NSControlStateValueOn;
    [self saveConfig];
}

- (void)resetPositionClicked:(id)sender {
    [self resetPosition];
}

- (void)baseChanged:(NSSlider *)s {
    _cfg.base_rate = lround(s.doubleValue * 2) / 2.0;
    [self applySpeed];
    [self saveConfig];
    [self refreshSettings];
}

- (void)toggleAdvanced:(id)sender {
    self.advOpen = !self.advOpen;
    [self setAdvancedVisible:self.advOpen];
}

- (void)mouseChanged:(NSSwitch *)s {
    _cfg.mouse_clicks = s.state == NSControlStateValueOn;
    if (g_tap) [self updateMouseTap];
    [self saveConfig];
    [self refreshSettings];
}

- (void)autostartChanged:(NSSwitch *)s {
    BOOL on = s.state == NSControlStateValueOn;
    if ([self writeAgent:on]) {
        _cfg.autostart = on;
        [self saveConfig];
    } else {
        ask(NSAlertStyleWarning, @"자동 실행 설정을 바꿀 수 없어요.", @"잠시 후 다시 시도해 주세요.", @[ @"확인" ]);
    }
    [self refreshSettings];
}

- (void)pauseChanged:(NSSwitch *)s {
    [self setPaused:s.state == NSControlStateValueOn];
}

- (void)openGitHub:(id)sender {
    [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:kGitHub]];
}

/// 크기 · 위치 잠금 · 반응 속도 · 마우스 클릭 반응 · 일시정지를 기본값으로 (캐릭터 · 위치 · 자동 실행은 유지).
- (void)resetDefaults:(id)sender {
    TxConfig d;
    tx_config_default(&d);
    _cfg.mouse_clicks = false;
    if (g_tap) [self updateMouseTap];
    _cfg.base_rate = d.base_rate;
    _cfg.min_mult = d.min_mult;
    _cfg.max_mult = d.max_mult;
    _cfg.locked = false;
    [self applySpeed];
    if (_cfg.paused) [self setPaused:NO];
    _cfg.scale_percent = self.panel ? tx_initial_scale(_info.width, _info.height) : 100;
    [self applyScale];
}

// 고급 설정: 치는 즉시 적용, 칸을 벗어나면 잘못된 값은 되돌린다
- (void)applyMultFields:(BOOL)finished {
    double lim[6];
    tx_limits(lim);
    double mn = [self.minField.stringValue stringByReplacingOccurrencesOfString:@"," withString:@"."].doubleValue;
    double mx = [self.maxField.stringValue stringByReplacingOccurrencesOfString:@"," withString:@"."].doubleValue;
    BOOL valid = mn >= lim[0] && mn <= lim[1] && mx >= lim[2] && mx <= lim[3] && mn < mx;
    if (valid && (mn != _cfg.min_mult || mx != _cfg.max_mult)) {
        _cfg.min_mult = mn;
        _cfg.max_mult = mx;
        [self applySpeed];
        [self saveConfig];
        [self refreshSettings];
    }
    if (finished) [self refreshMultFields];
}

- (void)controlTextDidChange:(NSNotification *)n {
    if (n.object == self.minField || n.object == self.maxField) [self applyMultFields:NO];
}

- (void)controlTextDidEndEditing:(NSNotification *)n {
    if (n.object == self.minField || n.object == self.maxField) [self applyMultFields:YES];
}

@end

// ============================================================================
// 진입점 (Rust main 에서 부른다)
// ============================================================================

int texter_mac_main(void) {
    @autoreleasepool {
        g_start = CACurrentMediaTime();
        NSApplication *app = NSApplication.sharedApplication;
        app.activationPolicy = NSApplicationActivationPolicyAccessory;
        g_app = [TXApp new];
        app.delegate = g_app;
        [app run];
    }
    return 0;
}
