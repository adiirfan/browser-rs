#import <AVFoundation/AVFoundation.h>
#import <CommonCrypto/CommonDigest.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <MediaPlayer/MediaPlayer.h>
#import <QuartzCore/QuartzCore.h>
#import <Security/Security.h>
#import <UIKit/UIKit.h>
#import <WebKit/WebKit.h>

#import "hb_bridge.h"

@interface HBMetalView : UIView
@property (nonatomic, assign) BOOL webInteractive;
@property (nonatomic, assign) CGFloat webTopPt;
@property (nonatomic, assign) CGFloat webBottomPt;
@end

extern void hb_metal_attach_view(HBMetalView *view);

static NSString *const kDesktopUA =
    @"Mozilla/5.0 (Macintosh; Intel Mac OS X 14_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

// True-Black dark mode CSS for pages when Dark Pages is toggled ON.
static NSString *const kDarkPagesCSS =
    @"html{filter:invert(92%) hue-rotate(180deg)!important;background:#000!important}"
    @"img,video,picture,canvas,svg,iframe,[style*='background-image']{filter:invert(100%) hue-rotate(180deg)!important}";

// Bridge shim so picker.js, video.js, long-press link/image menu, and HLS/MP4 stream sniffing work unmodified on WKWebView.
static NSString *const kBridgeShimJS = @"\
(() => {\n\
  if (window.__hbIosShim) return;\n\
  window.__hbIosShim = true;\n\
  window.JellyHolo = {\n\
    onPick: function(txt) {\n\
      try { window.webkit.messageHandlers.jhPicker.postMessage(String(txt || '')); } catch(_) {}\n\
    }\n\
  };\n\
  window.jhVideo = {\n\
    postMessage: function(msg) {\n\
      try { window.webkit.messageHandlers.jhVideo.postMessage(String(msg || '')); } catch(_) {}\n\
    }\n\
  };\n\
  // Sniff HLS/MP4 URLs from fetch & XHR for Watch in Holo Player\n\
  const sniff = (u) => {\n\
    if (typeof u !== 'string') return;\n\
    if (/\\.(m3u8|mp4|m4v|webm)(\\?|#|$)/i.test(u) && /^https?:/i.test(u)) {\n\
      try { window.webkit.messageHandlers.jhSniff.postMessage(u); } catch(_) {}\n\
    }\n\
  };\n\
  const origFetch = window.fetch;\n\
  if (origFetch) {\n\
    window.fetch = function(input, init) {\n\
      try { sniff(typeof input === 'string' ? input : (input && input.url)); } catch(_) {}\n\
      return origFetch.apply(this, arguments);\n\
    };\n\
  }\n\
  const origOpen = XMLHttpRequest.prototype.open;\n\
  XMLHttpRequest.prototype.open = function(m, url) {\n\
    try { sniff(url); } catch(_) {}\n\
    return origOpen.apply(this, arguments);\n\
  };\n\
  // Long-press link/image context hook for Holo LinkContext overlay\n\
  let lpTimer = null, lpX = 0, lpY = 0;\n\
  document.addEventListener('touchstart', function(e) {\n\
    if (lpTimer) { clearTimeout(lpTimer); lpTimer = null; }\n\
    if (!e.touches || e.touches.length !== 1) return;\n\
    const t = e.touches[0]; lpX = t.clientX; lpY = t.clientY;\n\
    let el = e.target;\n\
    let imgUrl = '', linkUrl = '';\n\
    while (el && el.nodeType === 1) {\n\
      if (!imgUrl && el.tagName === 'IMG' && el.src) imgUrl = el.src;\n\
      if (!linkUrl && el.tagName === 'A' && el.href) linkUrl = el.href;\n\
      el = el.parentElement;\n\
    }\n\
    const url = imgUrl || linkUrl;\n\
    if (!url || !/^https?:/i.test(url)) return;\n\
    const isImg = !!imgUrl;\n\
    lpTimer = setTimeout(function() {\n\
      lpTimer = null;\n\
      try { window.webkit.messageHandlers.jhLongPress.postMessage({ url: url, isImage: isImg }); } catch(_) {}\n\
    }, 600);\n\
  }, { passive: true, capture: true });\n\
  const cancelLp = () => { if (lpTimer) { clearTimeout(lpTimer); lpTimer = null; } };\n\
  document.addEventListener('touchmove', function(e) {\n\
    if (!lpTimer || !e.touches || !e.touches[0]) return;\n\
    const dx = e.touches[0].clientX - lpX, dy = e.touches[0].clientY - lpY;\n\
    if (dx*dx + dy*dy > 144) cancelLp();\n\
  }, { passive: true, capture: true });\n\
  document.addEventListener('touchend', cancelLp, { passive: true, capture: true });\n\
  document.addEventListener('touchcancel', cancelLp, { passive: true, capture: true });\n\
})();";

// Clean Find-in-page highlighter JS (supports query, next, prev, clear, and reports active/total).
static NSString *const kFindHelperJS = @"\
(() => {\n\
  if (window.__hbFind) return;\n\
  let marks = [], cur = -1;\n\
  function clear() {\n\
    for (const m of marks) {\n\
      const p = m.parentNode;\n\
      if (p) { p.replaceChild(document.createTextNode(m.textContent || ''), m); p.normalize(); }\n\
    }\n\
    marks = []; cur = -1;\n\
  }\n\
  function highlight(idx) {\n\
    if (!marks.length) { cur = -1; return { active: 0, total: 0 }; }\n\
    cur = ((idx % marks.length) + marks.length) % marks.length;\n\
    for (let i = 0; i < marks.length; i++) {\n\
      marks[i].style.background = (i === cur) ? '#33B5E5' : '#FFBB33';\n\
      marks[i].style.color = '#000';\n\
    }\n\
    try { marks[cur].scrollIntoView({ behavior: 'smooth', block: 'center' }); } catch(_) {}\n\
    return { active: cur + 1, total: marks.length };\n\
  }\n\
  function find(q) {\n\
    clear();\n\
    if (!q || !q.length) return { active: 0, total: 0 };\n\
    const needle = q.toLowerCase();\n\
    const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT);\n\
    const nodes = [];\n\
    let n;\n\
    while ((n = walker.nextNode())) {\n\
      const tag = n.parentElement ? n.parentElement.tagName : '';\n\
      if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT') continue;\n\
      if (n.nodeValue && n.nodeValue.toLowerCase().includes(needle)) nodes.push(n);\n\
      if (nodes.length > 500) break;\n\
    }\n\
    for (const tn of nodes) {\n\
      const txt = tn.nodeValue, low = txt.toLowerCase();\n\
      const frag = document.createDocumentFragment();\n\
      let pos = 0, idx;\n\
      while ((idx = low.indexOf(needle, pos)) !== -1 && marks.length < 400) {\n\
        if (idx > pos) frag.appendChild(document.createTextNode(txt.slice(pos, idx)));\n\
        const m = document.createElement('mark');\n\
        m.setAttribute('data-hb-find', '1');\n\
        m.style.cssText = 'background:#FFBB33;color:#000;padding:0;border-radius:2px';\n\
        m.textContent = txt.slice(idx, idx + q.length);\n\
        frag.appendChild(m); marks.push(m);\n\
        pos = idx + q.length;\n\
      }\n\
      if (pos < txt.length) frag.appendChild(document.createTextNode(txt.slice(pos)));\n\
      if (tn.parentNode) tn.parentNode.replaceChild(frag, tn);\n\
    }\n\
    return highlight(0);\n\
  }\n\
  window.__hbFind = { find, next: () => highlight(cur + 1), prev: () => highlight(cur - 1), clear };\n\
})();";

// Weak script message proxy so WKUserContentController never leaks closed tabs or controller.
@interface HBWeakScriptHandler : NSObject <WKScriptMessageHandler>
@property (nonatomic, weak) id<WKScriptMessageHandler> target;
@property (nonatomic, assign) uint64_t tabId;
@end

@implementation HBWeakScriptHandler
- (void)userContentController:(WKUserContentController *)ucc didReceiveScriptMessage:(WKScriptMessage *)message {
    [self.target userContentController:ucc didReceiveScriptMessage:message];
}
@end

@interface HBTab : NSObject
@property (nonatomic, assign) uint64_t tabId;
@property (nonatomic, strong) WKWebView *webView;
@property (nonatomic, assign) BOOL incognito;
@property (nonatomic, assign) BOOL desktop;
@property (nonatomic, assign) BOOL kvoAttached;
@property (nonatomic, assign) BOOL picking; // Element picker on: the page may not navigate or open windows
@end

@implementation HBTab
@end

@interface HBDownloadTaskInfo : NSObject
@property (nonatomic, assign) uint64_t downloadId;
@property (nonatomic, copy) NSString *destPath;
@property (nonatomic, copy) NSString *mime;
@end

@implementation HBDownloadTaskInfo
@end

@interface HBRootViewController : UIViewController <
    WKNavigationDelegate,
    WKUIDelegate,
    WKScriptMessageHandler,
    WKDownloadDelegate,
    UITextFieldDelegate,
    NSURLSessionDownloadDelegate,
    UIDocumentInteractionControllerDelegate,
    UIGestureRecognizerDelegate
>
@property (nonatomic, strong) UIView *videoContainer;
@property (nonatomic, strong) UIView *webContainer;
@property (nonatomic, strong) HBMetalView *metalView;
@property (nonatomic, strong) UITextField *urlField;
@property (nonatomic, strong) UITextField *findField;
@property (nonatomic, strong) UIScreenEdgePanGestureRecognizer *backSwipe;
@property (nonatomic, strong) UIScreenEdgePanGestureRecognizer *forwardSwipe;
@property (nonatomic, strong) CADisplayLink *displayLink;
@property (nonatomic, assign) BOOL rsInitialized;
@property (nonatomic, assign) BOOL needsRedraw;

@property (nonatomic, strong) NSMutableDictionary<NSNumber *, HBTab *> *tabs;
@property (nonatomic, strong) NSMutableDictionary<NSNumber *, WKWebView *> *pendingPopups;
@property (nonatomic, assign) uint64_t nextPopupToken;
@property (nonatomic, assign) uint64_t activeTabId;
@property (nonatomic, strong) WKWebsiteDataStore *privateDataStore;
@property (nonatomic, strong) NSArray<WKContentRuleList *> *contentRuleLists;
@property (nonatomic, assign) BOOL adblockEnabled;
@property (nonatomic, assign) BOOL jsEnabled;
@property (nonatomic, assign) BOOL forceDark;
@property (nonatomic, copy) NSString *pickerJs;
@property (nonatomic, copy) NSString *videoJs;

@property (nonatomic, strong) NSURLSession *downloadSession;
@property (nonatomic, strong) NSMutableDictionary<NSNumber *, HBDownloadTaskInfo *> *activeDownloads;
@property (nonatomic, strong) NSMutableDictionary<NSValue *, HBDownloadTaskInfo *> *wkDownloads;
@property (nonatomic, strong) UIDocumentInteractionController *docController;

// Embedded AVPlayer for Holo VideoPlayer screen
@property (nonatomic, strong) AVPlayer *avPlayer;
@property (nonatomic, strong) AVPlayerLayer *avPlayerLayer;
@property (nonatomic, strong) id avTimeObserver;
@property (nonatomic, copy) NSString *avTitle;
@property (nonatomic, assign) BOOL landscapeVideo;
@property (nonatomic, assign) BOOL suppressFieldEvent;
@end

static HBRootViewController *gRoot = nil;

static NSString *safeNSString(const char *s) {
    return s ? [NSString stringWithUTF8String:s] ?: @"" : @"";
}

static NSString *downloadsDirectory(void) {
    NSArray<NSString *> *paths = NSSearchPathForDirectoriesInDomains(NSDocumentDirectory, NSUserDomainMask, YES);
    NSString *docs = paths.firstObject ?: NSTemporaryDirectory();
    NSString *dir = [docs stringByAppendingPathComponent:@"Downloads"];
    [[NSFileManager defaultManager] createDirectoryAtPath:dir withIntermediateDirectories:YES attributes:nil error:nil];
    return dir;
}

static NSString *sanitizeFilename(NSString *name) {
    if (!name || name.length == 0) return @"download.bin";
    NSString *base = [name lastPathComponent];
    NSCharacterSet *bad = [NSCharacterSet characterSetWithCharactersInString:@"/\\:?*\"<>|"];
    NSString *clean = [[base componentsSeparatedByCharactersInSet:bad] componentsJoinedByString:@"_"];
    return clean.length > 0 ? clean : @"download.bin";
}

static NSString *uniquePathInDir(NSString *dir, NSString *filename) {
    NSString *clean = sanitizeFilename(filename);
    NSString *path = [dir stringByAppendingPathComponent:clean];
    NSFileManager *fm = [NSFileManager defaultManager];
    if (![fm fileExistsAtPath:path]) return path;
    NSString *stem = [clean stringByDeletingPathExtension];
    NSString *ext = [clean pathExtension];
    for (int i = 1; i < 1000; i++) {
        NSString *cand = ext.length > 0
            ? [NSString stringWithFormat:@"%@ (%d).%@", stem, i, ext]
            : [NSString stringWithFormat:@"%@ (%d)", stem, i];
        NSString *p = [dir stringByAppendingPathComponent:cand];
        if (![fm fileExistsAtPath:p]) return p;
    }
    return path;
}

static NSString *sha256Hex(NSData *data) {
    if (!data || data.length == 0) return @"";
    unsigned char hash[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(data.bytes, (CC_LONG)data.length, hash);
    NSMutableString *hex = [NSMutableString stringWithCapacity:CC_SHA256_DIGEST_LENGTH * 3];
    for (int i = 0; i < CC_SHA256_DIGEST_LENGTH; i++) {
        if (i > 0) [hex appendString:@":"];
        [hex appendFormat:@"%02X", hash[i]];
    }
    return hex;
}

static NSString *jsStringLiteral(NSString *s) {
    if (!s) return @"\"\"";
    NSData *d = [NSJSONSerialization dataWithJSONObject:@[s] options:0 error:nil];
    if (!d) return @"\"\"";
    NSString *arr = [[NSString alloc] initWithData:d encoding:NSUTF8StringEncoding];
    if (arr.length >= 2) {
        return [arr substringWithRange:NSMakeRange(1, arr.length - 2)];
    }
    return @"\"\"";
}

@implementation HBRootViewController

- (UIStatusBarStyle)preferredStatusBarStyle {
    return UIStatusBarStyleLightContent;
}

- (BOOL)prefersHomeIndicatorAutoHidden {
    return !self.videoContainer.hidden;
}

- (UIInterfaceOrientationMask)supportedInterfaceOrientations {
    if (self.landscapeVideo) {
        return UIInterfaceOrientationMaskLandscape;
    }
    return UIInterfaceOrientationMaskAllButUpsideDown;
}

- (void)viewDidLoad {
    [super viewDidLoad];
    gRoot = self;
    self.overrideUserInterfaceStyle = UIUserInterfaceStyleDark;
    self.view.backgroundColor = [UIColor blackColor];

    self.tabs = [NSMutableDictionary dictionary];
    self.pendingPopups = [NSMutableDictionary dictionary];
    self.activeDownloads = [NSMutableDictionary dictionary];
    self.wkDownloads = [NSMutableDictionary dictionary];
    self.nextPopupToken = 1;
    self.adblockEnabled = YES;
    self.jsEnabled = YES;
    self.forceDark = NO;
    self.contentRuleLists = @[];

    // Load bundled JS assets
    NSString *resPath = [[NSBundle mainBundle] resourcePath] ?: @"";
    self.pickerJs = [NSString stringWithContentsOfFile:[resPath stringByAppendingPathComponent:@"assets/picker.js"]
                                              encoding:NSUTF8StringEncoding error:nil] ?: @"";
    self.videoJs = [NSString stringWithContentsOfFile:[resPath stringByAppendingPathComponent:@"assets/video.js"]
                                             encoding:NSUTF8StringEncoding error:nil] ?: @"";

    // View stack: videoContainer -> webContainer -> metalView -> urlField / findField
    self.videoContainer = [[UIView alloc] initWithFrame:self.view.bounds];
    self.videoContainer.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    self.videoContainer.backgroundColor = [UIColor blackColor];
    self.videoContainer.hidden = YES;
    [self.view addSubview:self.videoContainer];

    self.webContainer = [[UIView alloc] initWithFrame:self.view.bounds];
    self.webContainer.backgroundColor = [UIColor blackColor];
    self.webContainer.clipsToBounds = YES;
    [self.view addSubview:self.webContainer];

    self.metalView = [[HBMetalView alloc] initWithFrame:self.view.bounds];
    self.metalView.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    [self.view addSubview:self.metalView];
    hb_metal_attach_view(self.metalView);

    self.urlField = [self makeHoloTextFieldWithReturnKey:UIReturnKeyGo keyboard:UIKeyboardTypeWebSearch];
    self.urlField.placeholder = @"Search or type web address";
    [self.urlField addTarget:self action:@selector(onUrlFieldChanged:) forControlEvents:UIControlEventEditingChanged];
    self.urlField.hidden = YES;
    [self.view addSubview:self.urlField];

    self.findField = [self makeHoloTextFieldWithReturnKey:UIReturnKeySearch keyboard:UIKeyboardTypeDefault];
    self.findField.placeholder = @"Find in page";
    [self.findField addTarget:self action:@selector(onFindFieldChanged:) forControlEvents:UIControlEventEditingChanged];
    self.findField.hidden = YES;
    [self.view addSubview:self.findField];

    self.backSwipe = [self addEdgeSwipe:UIRectEdgeLeft];
    self.forwardSwipe = [self addEdgeSwipe:UIRectEdgeRight];

    NSURLSessionConfiguration *dlCfg = [NSURLSessionConfiguration defaultSessionConfiguration];
    self.downloadSession = [NSURLSession sessionWithConfiguration:dlCfg delegate:self delegateQueue:[NSOperationQueue mainQueue]];

    [self setupRemoteMediaCommands];

    self.displayLink = [CADisplayLink displayLinkWithTarget:self selector:@selector(onDisplayLink:)];
    [self.displayLink addToRunLoop:[NSRunLoop mainRunLoop] forMode:NSRunLoopCommonModes];
    self.displayLink.paused = YES;
}

// ---- Edge swipes: left edge = back, right edge = forward ----

- (UIScreenEdgePanGestureRecognizer *)addEdgeSwipe:(UIRectEdge)edge {
    UIScreenEdgePanGestureRecognizer *g =
        [[UIScreenEdgePanGestureRecognizer alloc] initWithTarget:self action:@selector(onEdgeSwipe:)];
    g.edges = edge;
    g.delegate = self;
    [self.view addGestureRecognizer:g];
    return g;
}

- (void)onEdgeSwipe:(UIScreenEdgePanGestureRecognizer *)g {
    if (g.state != UIGestureRecognizerStateEnded) return;
    // Measure towards the middle of the screen so both edges share one check
    CGFloat dir = (g == self.backSwipe) ? 1.0 : -1.0;
    CGFloat dist = [g translationInView:self.view].x * dir;
    CGFloat speed = [g velocityInView:self.view].x * dir;
    if (speed < -100.0 || (dist < 60.0 && speed < 500.0)) return; // Dragged back or too short: cancelled
    if (g == self.backSwipe) {
        hb_rs_back(); // Same path as Android back: menus, screens, page history, child tabs
    } else {
        hb_host_go_forward(self.activeTabId);
    }
    [self requestRedraw];
}

- (BOOL)gestureRecognizerShouldBegin:(UIGestureRecognizer *)g {
    if (g == self.forwardSwipe) {
        return self.metalView.webInteractive && self.tabs[@(self.activeTabId)].webView.canGoForward;
    }
    return YES;
}

// Page scrolling waits for the edge swipe, otherwise the web view swallows it
- (BOOL)gestureRecognizer:(UIGestureRecognizer *)g shouldBeRequiredToFailByGestureRecognizer:(UIGestureRecognizer *)other {
    return (g == self.backSwipe || g == self.forwardSwipe) &&
        other != self.backSwipe && other != self.forwardSwipe &&
        [other isKindOfClass:[UIPanGestureRecognizer class]];
}

- (UITextField *)makeHoloTextFieldWithReturnKey:(UIReturnKeyType)retKey keyboard:(UIKeyboardType)kb {
    UITextField *tf = [[UITextField alloc] initWithFrame:CGRectZero];
    tf.delegate = self;
    tf.backgroundColor = [UIColor clearColor];
    tf.textColor = [UIColor colorWithRed:0xF0/255.0 green:0xF0/255.0 blue:0xF0/255.0 alpha:1.0];
    tf.tintColor = [UIColor colorWithRed:0x33/255.0 green:0xB5/255.0 blue:0xE5/255.0 alpha:1.0];
    tf.font = [UIFont systemFontOfSize:16.0];
    tf.autocorrectionType = UITextAutocorrectionTypeNo;
    tf.autocapitalizationType = UITextAutocapitalizationTypeNone;
    tf.spellCheckingType = UITextSpellCheckingTypeNo;
    tf.clearButtonMode = UITextFieldViewModeWhileEditing;
    tf.keyboardAppearance = UIKeyboardAppearanceDark;
    tf.keyboardType = kb;
    tf.returnKeyType = retKey;
    tf.leftView = [[UIView alloc] initWithFrame:CGRectMake(0, 0, 6, 1)];
    tf.leftViewMode = UITextFieldViewModeAlways;
    return tf;
}

- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    self.avPlayerLayer.frame = self.videoContainer.bounds;
    CGFloat scale = self.view.window.screen.scale ?: [UIScreen mainScreen].scale;
    CGSize sz = self.view.bounds.size;
    if (sz.width < 1 || sz.height < 1) return;

    UIEdgeInsets safe = self.view.safeAreaInsets;
    float wPx = (float)round(sz.width * scale);
    float hPx = (float)round(sz.height * scale);
    float topIns = (float)round(safe.top * scale);
    float botIns = (float)round(safe.bottom * scale);

    if (!self.rsInitialized) {
        self.rsInitialized = YES;
        NSArray<NSString *> *appSupport = NSSearchPathForDirectoriesInDomains(NSApplicationSupportDirectory, NSUserDomainMask, YES);
        NSString *dataDir = [appSupport.firstObject stringByAppendingPathComponent:@"HoloBrowser"];
        [[NSFileManager defaultManager] createDirectoryAtPath:dataDir withIntermediateDirectories:YES attributes:nil error:nil];
        NSString *resPath = [[NSBundle mainBundle] resourcePath] ?: @"";
        NSString *fontsDir = [resPath stringByAppendingPathComponent:@"fonts"];
        hb_rs_init(dataDir.UTF8String, fontsDir.UTF8String, resPath.UTF8String, (float)scale, wPx, hPx, topIns, botIns);
        [self requestRedraw];
    } else {
        hb_rs_resize(wPx, hPx, (float)scale, topIns, botIns);
        [self requestRedraw];
    }
}

- (void)requestRedraw {
    self.needsRedraw = YES;
    if (self.displayLink.paused) {
        self.displayLink.paused = NO;
    }
}

- (void)onDisplayLink:(CADisplayLink *)link {
    hb_rs_poll_async();
    BOOL wantsMore = hb_rs_render_frame();
    self.needsRedraw = NO;
    if (!wantsMore && !self.needsRedraw) {
        self.displayLink.paused = YES;
    }
}

// ---- WebView Layout & Lifecycle ----

- (void)syncWebViewLayoutVisible:(BOOL)visible interactive:(BOOL)interactive topPx:(int32_t)topPx bottomPx:(int32_t)bottomPx {
    CGFloat scale = self.view.window.screen.scale ?: [UIScreen mainScreen].scale;
    CGFloat topPt = (CGFloat)topPx / scale;
    CGFloat botPt = (CGFloat)bottomPx / scale;
    CGSize sz = self.view.bounds.size;
    CGFloat wh = MAX(0, sz.height - topPt - botPt);
    self.webContainer.frame = CGRectMake(0, topPt, sz.width, wh);
    self.webContainer.hidden = !visible;
    self.webContainer.userInteractionEnabled = interactive;

    self.metalView.webInteractive = (visible && interactive);
    self.metalView.webTopPt = topPt;
    self.metalView.webBottomPt = botPt;

    HBTab *tab = self.tabs[@(self.activeTabId)];
    if (tab && tab.webView) {
        tab.webView.frame = self.webContainer.bounds;
    }
}

- (WKWebViewConfiguration *)makeConfigurationIncognito:(BOOL)incognito tabId:(uint64_t)tabId {
    WKWebViewConfiguration *cfg = [[WKWebViewConfiguration alloc] init];
    if (incognito) {
        if (!self.privateDataStore) {
            self.privateDataStore = [WKWebsiteDataStore nonPersistentDataStore];
        }
        cfg.websiteDataStore = self.privateDataStore;
    } else {
        cfg.websiteDataStore = [WKWebsiteDataStore defaultDataStore];
    }
    cfg.allowsInlineMediaPlayback = YES;
    cfg.allowsPictureInPictureMediaPlayback = YES;
    cfg.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeNone;

    WKUserContentController *ucc = [[WKUserContentController alloc] init];
    [self configureUserContentController:ucc tabId:tabId];
    cfg.userContentController = ucc;
    return cfg;
}

- (void)configureUserContentController:(WKUserContentController *)ucc tabId:(uint64_t)tabId {
    // Message handlers via weak proxy (prevents retain cycles!)
    for (NSString *name in @[@"jhPicker", @"jhVideo", @"jhSniff", @"jhLongPress"]) {
        [ucc removeScriptMessageHandlerForName:name];
        HBWeakScriptHandler *proxy = [[HBWeakScriptHandler alloc] init];
        proxy.target = self;
        proxy.tabId = tabId;
        [ucc addScriptMessageHandler:proxy name:name];
    }
    [ucc removeAllUserScripts];
    [ucc addUserScript:[[WKUserScript alloc] initWithSource:kBridgeShimJS
                                              injectionTime:WKUserScriptInjectionTimeAtDocumentStart
                                           forMainFrameOnly:NO]];
    if (self.videoJs.length > 0) {
        [ucc addUserScript:[[WKUserScript alloc] initWithSource:self.videoJs
                                                  injectionTime:WKUserScriptInjectionTimeAtDocumentEnd
                                               forMainFrameOnly:NO]];
    }
    if (self.adblockEnabled) {
        for (WKContentRuleList *rl in self.contentRuleLists) {
            [ucc addContentRuleList:rl];
        }
    }
}

- (void)configureWebView:(WKWebView *)wv forTab:(HBTab *)tab {
    wv.navigationDelegate = self;
    wv.UIDelegate = self;
    wv.allowsBackForwardNavigationGestures = NO; // Replaced by backSwipe / forwardSwipe
    wv.opaque = YES;
    wv.backgroundColor = [UIColor blackColor];
    wv.scrollView.backgroundColor = [UIColor blackColor];
    wv.autoresizingMask = UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight;
    wv.frame = self.webContainer.bounds;
    wv.customUserAgent = tab.desktop ? kDesktopUA : nil;
    wv.configuration.defaultWebpagePreferences.allowsContentJavaScript = self.jsEnabled;
    if (@available(iOS 13.0, *)) {
        wv.configuration.defaultWebpagePreferences.preferredContentMode =
            tab.desktop ? WKContentModeDesktop : WKContentModeMobile;
    }

    for (NSString *kp in @[@"estimatedProgress", @"title", @"URL", @"canGoBack", @"canGoForward"]) {
        [wv addObserver:self forKeyPath:kp options:NSKeyValueObservingOptionNew context:(__bridge void *)tab];
    }
    tab.kvoAttached = YES;
}

- (void)createWebViewTabId:(uint64_t)tabId incognito:(BOOL)incognito desktop:(BOOL)desktop url:(NSString *)url {
    [self closeWebViewTabId:tabId];
    WKWebViewConfiguration *cfg = [self makeConfigurationIncognito:incognito tabId:tabId];
    WKWebView *wv = [[WKWebView alloc] initWithFrame:self.webContainer.bounds configuration:cfg];
    HBTab *tab = [[HBTab alloc] init];
    tab.tabId = tabId;
    tab.webView = wv;
    tab.incognito = incognito;
    tab.desktop = desktop;
    [self configureWebView:wv forTab:tab];

    self.tabs[@(tabId)] = tab;
    if (self.activeTabId == 0 || self.activeTabId == tabId) {
        [self switchWebViewTabId:tabId];
    }
    if (url.length > 0 && ![url isEqualToString:@"about:blank"]) {
        [self loadUrl:url inTabId:tabId];
    }
}

- (void)attachPopupWebViewTabId:(uint64_t)tabId token:(uint64_t)token incognito:(BOOL)incognito desktop:(BOOL)desktop {
    WKWebView *wv = self.pendingPopups[@(token)];
    [self.pendingPopups removeObjectForKey:@(token)];
    if (!wv) {
        [self createWebViewTabId:tabId incognito:incognito desktop:desktop url:@""];
        return;
    }
    HBTab *tab = [[HBTab alloc] init];
    tab.tabId = tabId;
    tab.webView = wv;
    tab.incognito = incognito;
    tab.desktop = desktop;
    [self configureUserContentController:wv.configuration.userContentController tabId:tabId];
    [self configureWebView:wv forTab:tab];
    self.tabs[@(tabId)] = tab;
    [self switchWebViewTabId:tabId];
}

- (void)switchWebViewTabId:(uint64_t)tabId {
    self.activeTabId = tabId;
    for (UIView *sub in self.webContainer.subviews) {
        [sub removeFromSuperview];
    }
    HBTab *tab = self.tabs[@(tabId)];
    if (tab && tab.webView) {
        tab.webView.frame = self.webContainer.bounds;
        [self.webContainer addSubview:tab.webView];
    }
}

- (void)closeWebViewTabId:(uint64_t)tabId {
    HBTab *tab = self.tabs[@(tabId)];
    if (!tab) return;
    WKWebView *wv = tab.webView;
    if (wv) {
        if (tab.kvoAttached) {
            for (NSString *kp in @[@"estimatedProgress", @"title", @"URL", @"canGoBack", @"canGoForward"]) {
                @try { [wv removeObserver:self forKeyPath:kp context:(__bridge void *)tab]; } @catch (__unused NSException *e) {}
            }
            tab.kvoAttached = NO;
        }
        [wv stopLoading];
        wv.navigationDelegate = nil;
        wv.UIDelegate = nil;
        for (NSString *name in @[@"jhPicker", @"jhVideo", @"jhSniff", @"jhLongPress"]) {
            [wv.configuration.userContentController removeScriptMessageHandlerForName:name];
        }
        [wv removeFromSuperview];
    }
    BOOL wasPrivate = tab.incognito;
    [self.tabs removeObjectForKey:@(tabId)];
    if (wasPrivate) {
        BOOL anyPrivate = NO;
        for (HBTab *other in self.tabs.allValues) {
            if (other.incognito) { anyPrivate = YES; break; }
        }
        if (!anyPrivate) {
            self.privateDataStore = nil; // Wipe ephemeral private session completely
        }
    }
}

- (void)loadUrl:(NSString *)urlStr inTabId:(uint64_t)tabId {
    HBTab *tab = self.tabs[@(tabId)];
    if (!tab || !tab.webView || urlStr.length == 0) return;
    if ([urlStr isEqualToString:@"about:blank"]) {
        [tab.webView loadHTMLString:@"<!doctype html><html><body style='background:#000'></body></html>" baseURL:nil];
        return;
    }
    if ([urlStr hasPrefix:@"file://"]) {
        NSURL *fileUrl = [NSURL URLWithString:urlStr];
        if (fileUrl) {
            [tab.webView loadFileURL:fileUrl allowingReadAccessToURL:[fileUrl URLByDeletingLastPathComponent]];
            return;
        }
    }
    NSURL *u = [NSURL URLWithString:urlStr];
    if (!u) {
        NSString *enc = [urlStr stringByAddingPercentEncodingWithAllowedCharacters:[NSCharacterSet URLFragmentAllowedCharacterSet]];
        u = [NSURL URLWithString:enc ?: @""];
    }
    if (u) {
        NSMutableURLRequest *req = [NSMutableURLRequest requestWithURL:u];
        [tab.webView loadRequest:req];
    }
}

- (void)applyWebSettingsJs:(BOOL)js forceDark:(BOOL)forceDark adblock:(BOOL)adblock {
    self.jsEnabled = js;
    self.forceDark = forceDark;
    self.adblockEnabled = adblock;
    for (HBTab *tab in self.tabs.allValues) {
        WKWebView *wv = tab.webView;
        if (!wv) continue;
        wv.configuration.defaultWebpagePreferences.allowsContentJavaScript = js;
        WKUserContentController *ucc = wv.configuration.userContentController;
        [ucc removeAllContentRuleLists];
        if (adblock) {
            for (WKContentRuleList *rl in self.contentRuleLists) {
                [ucc addContentRuleList:rl];
            }
        }
        [self applyDarkModeToWebView:wv];
    }
}

- (void)applyDarkModeToWebView:(WKWebView *)wv {
    if (!wv) return;
    if (self.forceDark) {
        NSString *js = [NSString stringWithFormat:
            @"(() => { let s = document.getElementById('__jh_dark_css'); "
            @"if (!s) { s = document.createElement('style'); s.id = '__jh_dark_css'; (document.head||document.documentElement).appendChild(s); } "
            @"s.textContent = %@; })();", jsStringLiteral(kDarkPagesCSS)];
        [wv evaluateJavaScript:js completionHandler:nil];
    } else {
        [wv evaluateJavaScript:@"(() => { const s = document.getElementById('__jh_dark_css'); if (s) s.remove(); })();"
             completionHandler:nil];
    }
}

- (void)injectHideCss:(NSString *)css intoWebView:(WKWebView *)wv {
    if (!wv) return;
    if (css.length == 0) return;
    NSString *js = [NSString stringWithFormat:
        @"(() => { let s = document.getElementById('__jh_hide_css'); "
        @"if (!s) { s = document.createElement('style'); s.id = '__jh_hide_css'; (document.head||document.documentElement).appendChild(s); } "
        @"s.textContent = %@; })();", jsStringLiteral(css)];
    [wv evaluateJavaScript:js completionHandler:nil];
}

// ---- KVO for progress, title, URL, back/forward ----

- (void)observeValueForKeyPath:(NSString *)keyPath ofObject:(id)object change:(NSDictionary *)change context:(void *)context {
    HBTab *tab = (__bridge HBTab *)context;
    if (!tab || !tab.webView || object != tab.webView) return;
    WKWebView *wv = tab.webView;
    if ([keyPath isEqualToString:@"estimatedProgress"]) {
        int32_t pct = (int32_t)lround(wv.estimatedProgress * 100.0);
        hb_rs_page_progress(tab.tabId, pct);
    } else if ([keyPath isEqualToString:@"title"]) {
        NSString *t = wv.title ?: @"";
        if (t.length > 0) hb_rs_page_title(tab.tabId, t.UTF8String);
    } else if ([keyPath isEqualToString:@"URL"] || [keyPath isEqualToString:@"canGoBack"] || [keyPath isEqualToString:@"canGoForward"]) {
        NSString *u = wv.URL.absoluteString ?: @"";
        hb_rs_history_updated(tab.tabId, u.UTF8String, wv.canGoBack, wv.canGoForward);
    }
    [self requestRedraw];
}

// ---- WKNavigationDelegate ----

- (HBTab *)tabForWebView:(WKWebView *)wv {
    for (HBTab *tab in self.tabs.allValues) {
        if (tab.webView == wv) return tab;
    }
    return nil;
}

- (void)webView:(WKWebView *)webView decidePolicyForNavigationAction:(WKNavigationAction *)action decisionHandler:(void (^)(WKNavigationActionPolicy))decisionHandler {
    NSURL *url = action.request.URL;
    NSString *urlStr = url.absoluteString ?: @"";
    NSString *fromStr = webView.URL.absoluteString ?: @"";

    // Picking an element must never open it. Checked here as well as in picker.js, because
    // the page's own scripts can still react to the tap.
    if ((!action.targetFrame || action.targetFrame.isMainFrame) && [self tabForWebView:webView].picking) {
        decisionHandler(WKNavigationActionPolicyCancel);
        return;
    }

    // Block known ad/tracker popup redirects via adblock-rust
    if (action.targetFrame.isMainFrame && fromStr.length > 0 && urlStr.length > 0) {
        if (hb_rs_should_block_page(urlStr.UTF8String, fromStr.UTF8String)) {
            decisionHandler(WKNavigationActionPolicyCancel);
            return;
        }
    }

    if ([url.scheme.lowercaseString isEqualToString:@"magnet"]) {
        hb_rs_open_url(urlStr.UTF8String);
        [self requestRedraw];
        decisionHandler(WKNavigationActionPolicyCancel);
        return;
    }

    // Non-http(s) external schemes (mailto:, tel:, itms-services:, etc.)
    NSString *scheme = url.scheme.lowercaseString ?: @"";
    if (scheme.length > 0 && ![scheme isEqualToString:@"http"] && ![scheme isEqualToString:@"https"] &&
        ![scheme isEqualToString:@"about"] && ![scheme isEqualToString:@"file"] &&
        ![scheme isEqualToString:@"data"] && ![scheme isEqualToString:@"blob"] &&
        ![scheme isEqualToString:@"javascript"]) {
        if ([[UIApplication sharedApplication] canOpenURL:url]) {
            [[UIApplication sharedApplication] openURL:url options:@{} completionHandler:nil];
        }
        decisionHandler(WKNavigationActionPolicyCancel);
        return;
    }

    // Target _blank without popup: open in child tab
    if (action.targetFrame == nil && urlStr.length > 0) {
        HBTab *tab = [self tabForWebView:webView];
        if (tab) {
            hb_rs_open_child_tab(tab.tabId, urlStr.UTF8String);
            [self requestRedraw];
            decisionHandler(WKNavigationActionPolicyCancel);
            return;
        }
    }

    if (@available(iOS 14.5, *)) {
        if (action.shouldPerformDownload) {
            // Links marked as downloads go through our own list, which also spots .torrent files
            if ([scheme isEqualToString:@"http"] || [scheme isEqualToString:@"https"]) {
                hb_rs_download_requested(urlStr.UTF8String, (url.lastPathComponent ?: @"").UTF8String, "", 0);
                [self requestRedraw];
                decisionHandler(WKNavigationActionPolicyCancel);
                return;
            }
            decisionHandler(WKNavigationActionPolicyDownload);
            return;
        }
    }
    decisionHandler(WKNavigationActionPolicyAllow);
}

- (void)webView:(WKWebView *)webView decidePolicyForNavigationResponse:(WKNavigationResponse *)response decisionHandler:(void (^)(WKNavigationResponsePolicy))decisionHandler {
    if (!response.canShowMIMEType) {
        NSString *urlStr = response.response.URL.absoluteString ?: @"";
        NSString *filename = response.response.suggestedFilename ?: @"download.bin";
        NSString *mime = response.response.MIMEType ?: @"application/octet-stream";
        hb_rs_download_requested(urlStr.UTF8String, filename.UTF8String, mime.UTF8String, 0);
        [self requestRedraw];
        decisionHandler(WKNavigationResponsePolicyCancel);
        return;
    }
    decisionHandler(WKNavigationResponsePolicyAllow);
}

- (void)webView:(WKWebView *)webView didStartProvisionalNavigation:(WKNavigation *)navigation {
    HBTab *tab = [self tabForWebView:webView];
    if (!tab) return;
    NSString *u = webView.URL.absoluteString ?: @"";
    hb_rs_page_started(tab.tabId, u.UTF8String);
    [self requestRedraw];
}

- (void)webView:(WKWebView *)webView didCommitNavigation:(WKNavigation *)navigation {
    NSString *u = webView.URL.absoluteString ?: @"";
    [self applyDarkModeToWebView:webView];
    if (u.length > 0) {
        char *css = hb_rs_hide_css_for_url(u.UTF8String);
        if (css) {
            [self injectHideCss:safeNSString(css) intoWebView:webView];
            hb_rs_free_str(css);
        }
    }
}

- (void)webView:(WKWebView *)webView didFinishNavigation:(WKNavigation *)navigation {
    HBTab *tab = [self tabForWebView:webView];
    if (!tab) return;
    NSString *u = webView.URL.absoluteString ?: @"";
    NSString *t = webView.title ?: @"";

    // Extract SSL certificate summary for Holo SSL Inspector
    BOOL hasSsl = NO;
    NSString *subject = @"", *issuer = @"", *validFrom = @"", *validTo = @"", *fp = @"";
    SecTrustRef trust = webView.serverTrust;
    if (trust) {
        CFArrayRef chain = SecTrustCopyCertificateChain(trust);
        if (chain && CFArrayGetCount(chain) > 0) {
            SecCertificateRef leaf = (SecCertificateRef)CFArrayGetValueAtIndex(chain, 0);
            if (leaf) {
                hasSsl = YES;
                CFStringRef sum = SecCertificateCopySubjectSummary(leaf);
                if (sum) { subject = (__bridge_transfer NSString *)sum; }
                CFDataRef der = SecCertificateCopyData(leaf);
                if (der) {
                    NSData *derData = (__bridge_transfer NSData *)der;
                    fp = sha256Hex(derData);
                }
                if (CFArrayGetCount(chain) > 1) {
                    SecCertificateRef iss = (SecCertificateRef)CFArrayGetValueAtIndex(chain, 1);
                    CFStringRef issSum = iss ? SecCertificateCopySubjectSummary(iss) : NULL;
                    if (issSum) { issuer = (__bridge_transfer NSString *)issSum; }
                }
            }
        }
        if (chain) CFRelease(chain);
    }

    hb_rs_page_finished(
        tab.tabId, u.UTF8String, t.UTF8String, webView.canGoBack, webView.canGoForward,
        hasSsl, subject.UTF8String, issuer.UTF8String, validFrom.UTF8String, validTo.UTF8String, fp.UTF8String
    );
    [self applyDarkModeToWebView:webView];
    if (u.length > 0) {
        char *css = hb_rs_hide_css_for_url(u.UTF8String);
        if (css) {
            [self injectHideCss:safeNSString(css) intoWebView:webView];
            hb_rs_free_str(css);
        }
    }
    [self requestRedraw];
}

// ---- WKUIDelegate (Popups, JS alerts, window.close) ----

- (WKWebView *)webView:(WKWebView *)webView
    createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
               forNavigationAction:(WKNavigationAction *)action
                    windowFeatures:(WKWindowFeatures *)windowFeatures {
    NSString *urlStr = action.request.URL.absoluteString ?: @"";
    NSString *fromStr = webView.URL.absoluteString ?: @"";
    if (fromStr.length > 0 && urlStr.length > 0 && hb_rs_should_block_page(urlStr.UTF8String, fromStr.UTF8String)) {
        return nil;
    }
    HBTab *parent = [self tabForWebView:webView];
    if (!parent || parent.picking) return nil;
    WKWebView *popup = [[WKWebView alloc] initWithFrame:self.webContainer.bounds configuration:configuration];
    uint64_t token = self.nextPopupToken++;
    self.pendingPopups[@(token)] = popup;
    hb_rs_open_popup_tab(parent.tabId, token);
    [self requestRedraw];
    return popup;
}

- (void)webViewDidClose:(WKWebView *)webView {
    HBTab *tab = [self tabForWebView:webView];
    if (tab) {
        hb_rs_close_tab_by_id(tab.tabId);
        [self requestRedraw];
    }
}

- (void)webView:(WKWebView *)webView runJavaScriptAlertPanelWithMessage:(NSString *)message initiatedByFrame:(WKFrameInfo *)frame completionHandler:(void (^)(void))completionHandler {
    UIAlertController *ac = [UIAlertController alertControllerWithTitle:frame.request.URL.host ?: @"Page"
                                                                message:message
                                                         preferredStyle:UIAlertControllerStyleAlert];
    [ac addAction:[UIAlertAction actionWithTitle:@"OK" style:UIAlertActionStyleDefault handler:^(__unused UIAlertAction *a) {
        completionHandler();
    }]];
    [self presentViewController:ac animated:YES completion:nil];
}

- (void)webView:(WKWebView *)webView runJavaScriptConfirmPanelWithMessage:(NSString *)message initiatedByFrame:(WKFrameInfo *)frame completionHandler:(void (^)(BOOL))completionHandler {
    UIAlertController *ac = [UIAlertController alertControllerWithTitle:frame.request.URL.host ?: @"Confirm"
                                                                message:message
                                                         preferredStyle:UIAlertControllerStyleAlert];
    [ac addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:^(__unused UIAlertAction *a) {
        completionHandler(NO);
    }]];
    [ac addAction:[UIAlertAction actionWithTitle:@"OK" style:UIAlertActionStyleDefault handler:^(__unused UIAlertAction *a) {
        completionHandler(YES);
    }]];
    [self presentViewController:ac animated:YES completion:nil];
}

- (void)webView:(WKWebView *)webView runJavaScriptTextInputPanelWithPrompt:(NSString *)prompt defaultText:(NSString *)defaultText initiatedByFrame:(WKFrameInfo *)frame completionHandler:(void (^)(NSString *))completionHandler {
    UIAlertController *ac = [UIAlertController alertControllerWithTitle:frame.request.URL.host ?: @"Prompt"
                                                                message:prompt
                                                         preferredStyle:UIAlertControllerStyleAlert];
    [ac addTextFieldWithConfigurationHandler:^(UITextField *tf) { tf.text = defaultText; }];
    [ac addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:^(__unused UIAlertAction *a) {
        completionHandler(nil);
    }]];
    [ac addAction:[UIAlertAction actionWithTitle:@"OK" style:UIAlertActionStyleDefault handler:^(__unused UIAlertAction *a) {
        completionHandler(ac.textFields.firstObject.text);
    }]];
    [self presentViewController:ac animated:YES completion:nil];
}

// ---- WKScriptMessageHandler ----

- (void)userContentController:(WKUserContentController *)ucc didReceiveScriptMessage:(WKScriptMessage *)message {
    HBTab *tab = [self tabForWebView:message.webView];
    uint64_t tabId = tab ? tab.tabId : self.activeTabId;
    if ([message.name isEqualToString:@"jhPicker"]) {
        NSString *s = [message.body isKindOfClass:[NSString class]] ? message.body : @"";
        hb_rs_picker_selection(s.UTF8String);
    } else if ([message.name isEqualToString:@"jhVideo"]) {
        NSString *s = [message.body isKindOfClass:[NSString class]] ? message.body : @"";
        hb_rs_video_state(tabId, s.UTF8String);
    } else if ([message.name isEqualToString:@"jhSniff"]) {
        NSString *s = [message.body isKindOfClass:[NSString class]] ? message.body : @"";
        if (s.length > 0) hb_rs_sniffed_stream(tabId, s.UTF8String);
    } else if ([message.name isEqualToString:@"jhLongPress"]) {
        if ([message.body isKindOfClass:[NSDictionary class]]) {
            NSDictionary *d = message.body;
            NSString *url = [d[@"url"] isKindOfClass:[NSString class]] ? d[@"url"] : @"";
            BOOL isImg = [d[@"isImage"] boolValue];
            if (url.length > 0) hb_rs_long_press_link(url.UTF8String, isImg);
        }
    }
    [self requestRedraw];
}

// ---- Tab Thumbnail Capture (256x256 RGBA8) ----

- (void)captureTabThumb:(uint64_t)tabId {
    HBTab *tab = self.tabs[@(tabId)];
    if (!tab || !tab.webView || tab.webView.bounds.size.width < 1) return;
    WKSnapshotConfiguration *cfg = [[WKSnapshotConfiguration alloc] init];
    cfg.snapshotWidth = @(256);
    [tab.webView takeSnapshotWithConfiguration:cfg completionHandler:^(UIImage *image, NSError *err) {
        if (!image || err) return;
        const size_t dim = 256;
        uint8_t *buf = calloc(dim * dim, 4);
        if (!buf) return;
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGContextRef ctx = CGBitmapContextCreate(buf, dim, dim, 8, dim * 4, cs,
            kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
        CGColorSpaceRelease(cs);
        if (ctx) {
            // Fill dark background, then draw aspect-fill top-aligned thumbnail
            CGContextSetRGBFillColor(ctx, 0.08, 0.08, 0.08, 1.0);
            CGContextFillRect(ctx, CGRectMake(0, 0, dim, dim));
            CGSize isz = image.size;
            if (isz.width > 0 && isz.height > 0) {
                CGFloat scale = MAX((CGFloat)dim / isz.width, (CGFloat)dim / isz.height);
                CGFloat dw = isz.width * scale;
                CGFloat dh = isz.height * scale;
                CGFloat dx = ((CGFloat)dim - dw) * 0.5;
                CGFloat dy = (CGFloat)dim - dh; // CoreGraphics origin is bottom-left; top-align!
                CGContextDrawImage(ctx, CGRectMake(dx, dy, dw, dh), image.CGImage);
            }
            CGContextRelease(ctx);
            hb_rs_tab_thumb(tabId, buf, dim * dim * 4);
            [self requestRedraw];
        }
        free(buf);
    }];
}

// ---- Native URL & Find Input ----

- (void)showUrlInput:(BOOL)show text:(NSString *)text selectAll:(BOOL)selectAll
               topPx:(int32_t)topPx heightPx:(int32_t)heightPx leftPx:(int32_t)leftPx rightPx:(int32_t)rightPx {
    if (!show) {
        [self.urlField resignFirstResponder];
        self.urlField.hidden = YES;
        return;
    }
    CGFloat scale = self.view.window.screen.scale ?: [UIScreen mainScreen].scale;
    CGFloat leftPt = (CGFloat)leftPx / scale;
    CGFloat rightPt = (CGFloat)rightPx / scale;
    CGFloat y = (CGFloat)topPx / scale;
    CGFloat w = MAX(60, self.view.bounds.size.width - leftPt - rightPt);
    CGFloat h = MAX(28, (CGFloat)heightPx / scale);
    self.urlField.frame = CGRectMake(leftPt, y, w, h);
    self.suppressFieldEvent = YES;
    self.urlField.text = text ?: @"";
    self.suppressFieldEvent = NO;
    self.urlField.hidden = NO;
    [self.view bringSubviewToFront:self.urlField];
    [self.urlField becomeFirstResponder];
    if (selectAll && self.urlField.text.length > 0) {
        dispatch_async(dispatch_get_main_queue(), ^{
            [self.urlField selectAll:nil];
        });
    }
}

- (void)showFindInput:(BOOL)show text:(NSString *)text
                topPx:(int32_t)topPx heightPx:(int32_t)heightPx leftPx:(int32_t)leftPx rightPx:(int32_t)rightPx {
    if (!show) {
        [self.findField resignFirstResponder];
        self.findField.hidden = YES;
        return;
    }
    CGFloat scale = self.view.window.screen.scale ?: [UIScreen mainScreen].scale;
    CGFloat leftPt = (CGFloat)leftPx / scale;
    CGFloat rightPt = (CGFloat)rightPx / scale;
    CGFloat y = (CGFloat)topPx / scale;
    CGFloat w = MAX(60, self.view.bounds.size.width - leftPt - rightPt);
    CGFloat h = MAX(28, (CGFloat)heightPx / scale);
    self.findField.frame = CGRectMake(leftPt, y, w, h);
    self.suppressFieldEvent = YES;
    self.findField.text = text ?: @"";
    self.suppressFieldEvent = NO;
    self.findField.hidden = NO;
    [self.view bringSubviewToFront:self.findField];
    [self.findField becomeFirstResponder];
}

- (void)onUrlFieldChanged:(UITextField *)tf {
    if (self.suppressFieldEvent) return;
    hb_rs_url_text_changed((tf.text ?: @"").UTF8String);
    [self requestRedraw];
}

- (void)onFindFieldChanged:(UITextField *)tf {
    if (self.suppressFieldEvent) return;
    hb_rs_find_text_changed((tf.text ?: @"").UTF8String);
    [self requestRedraw];
}

- (BOOL)textFieldShouldReturn:(UITextField *)tf {
    if (tf == self.urlField) {
        NSString *t = tf.text ?: @"";
        [tf resignFirstResponder];
        hb_rs_url_submitted(t.UTF8String);
        [self requestRedraw];
        return YES;
    }
    if (tf == self.findField) {
        [tf resignFirstResponder];
        [self findNextInTab:self.activeTabId forward:YES];
        return YES;
    }
    return YES;
}

// ---- Find in Page ----

- (void)findInTab:(uint64_t)tabId query:(NSString *)query {
    HBTab *tab = self.tabs[@(tabId)];
    if (!tab || !tab.webView) return;
    NSString *js = [NSString stringWithFormat:@"%@\nwindow.__hbFind.find(%@);", kFindHelperJS, jsStringLiteral(query)];
    [tab.webView evaluateJavaScript:js completionHandler:^(id res, NSError *err) {
        if (!err && [res isKindOfClass:[NSDictionary class]]) {
            hb_rs_find_results([res[@"active"] intValue], [res[@"total"] intValue]);
            [self requestRedraw];
        }
    }];
}

- (void)findNextInTab:(uint64_t)tabId forward:(BOOL)forward {
    HBTab *tab = self.tabs[@(tabId)];
    if (!tab || !tab.webView) return;
    NSString *js = forward ? @"window.__hbFind && window.__hbFind.next();" : @"window.__hbFind && window.__hbFind.prev();";
    [tab.webView evaluateJavaScript:js completionHandler:^(id res, NSError *err) {
        if (!err && [res isKindOfClass:[NSDictionary class]]) {
            hb_rs_find_results([res[@"active"] intValue], [res[@"total"] intValue]);
            [self requestRedraw];
        }
    }];
}

- (void)clearFindInTab:(uint64_t)tabId {
    HBTab *tab = self.tabs[@(tabId)];
    if (!tab || !tab.webView) return;
    [tab.webView evaluateJavaScript:@"window.__hbFind && window.__hbFind.clear();" completionHandler:nil];
}

// ---- WKContentRuleListStore (adblock-rust compiled JSON) ----

- (void)installContentBlockers:(NSArray<NSString *> *)jsons enabled:(BOOL)enabled {
    self.adblockEnabled = enabled;
    if (jsons.count == 0) {
        self.contentRuleLists = @[];
        for (HBTab *tab in self.tabs.allValues) {
            [tab.webView.configuration.userContentController removeAllContentRuleLists];
        }
        return;
    }
    NSMutableArray<WKContentRuleList *> *compiled = [NSMutableArray array];
    dispatch_group_t grp = dispatch_group_create();
    for (NSUInteger i = 0; i < jsons.count; i++) {
        NSString *ident = [NSString stringWithFormat:@"holo_adblock_%lu", (unsigned long)i];
        NSString *json = jsons[i];
        dispatch_group_enter(grp);
        [[WKContentRuleListStore defaultStore] compileContentRuleListForIdentifier:ident
                                                            encodedContentRuleList:json
                                                                 completionHandler:^(WKContentRuleList *ruleList, NSError *err) {
            if (ruleList) {
                @synchronized (compiled) { [compiled addObject:ruleList]; }
            } else if (err) {
                NSLog(@"HBAdblock: WKContentRuleList compile error [%@]: %@", ident, err);
            }
            dispatch_group_leave(grp);
        }];
    }
    dispatch_group_notify(grp, dispatch_get_main_queue(), ^{
        self.contentRuleLists = [compiled copy];
        for (HBTab *tab in self.tabs.allValues) {
            WKUserContentController *ucc = tab.webView.configuration.userContentController;
            [ucc removeAllContentRuleLists];
            if (self.adblockEnabled) {
                for (WKContentRuleList *rl in self.contentRuleLists) {
                    [ucc addContentRuleList:rl];
                }
            }
        }
    });
}

// ---- Downloads (NSURLSessionDownloadDelegate) ----

- (void)startDownloadId:(uint64_t)dlId url:(NSString *)urlStr filename:(NSString *)filename mime:(NSString *)mime {
    NSURL *u = [NSURL URLWithString:urlStr];
    if (!u) {
        hb_rs_download_progress(dlId, 0, 0, "", 2, "Invalid URL");
        [self requestRedraw];
        return;
    }
    NSString *dest = uniquePathInDir(downloadsDirectory(), filename);
    HBDownloadTaskInfo *info = [[HBDownloadTaskInfo alloc] init];
    info.downloadId = dlId;
    info.destPath = dest;
    info.mime = mime;
    NSURLSessionDownloadTask *task = [self.downloadSession downloadTaskWithURL:u];
    self.activeDownloads[@(task.taskIdentifier)] = info;
    [task resume];
}

- (void)URLSession:(NSURLSession *)session downloadTask:(NSURLSessionDownloadTask *)task
      didWriteData:(int64_t)bytesWritten totalBytesWritten:(int64_t)totalBytesWritten
totalBytesExpectedToWrite:(int64_t)totalBytesExpectedToWrite {
    HBDownloadTaskInfo *info = self.activeDownloads[@(task.taskIdentifier)];
    if (!info) return;
    uint64_t total = totalBytesExpectedToWrite > 0 ? (uint64_t)totalBytesExpectedToWrite : 0;
    hb_rs_download_progress(info.downloadId, (uint64_t)MAX(0, totalBytesWritten), total, info.destPath.UTF8String, 0, "");
    [self requestRedraw];
}

- (void)URLSession:(NSURLSession *)session downloadTask:(NSURLSessionDownloadTask *)task didFinishDownloadingToURL:(NSURL *)location {
    HBDownloadTaskInfo *info = self.activeDownloads[@(task.taskIdentifier)];
    if (!info) return;
    NSError *err = nil;
    NSFileManager *fm = [NSFileManager defaultManager];
    [fm removeItemAtPath:info.destPath error:nil];
    BOOL ok = [fm moveItemAtURL:location toURL:[NSURL fileURLWithPath:info.destPath] error:&err];
    uint64_t sz = 0;
    if (ok) {
        NSDictionary *attrs = [fm attributesOfItemAtPath:info.destPath error:nil];
        sz = [attrs fileSize];
        hb_rs_download_progress(info.downloadId, sz, sz, info.destPath.UTF8String, 1, "");
    } else {
        hb_rs_download_progress(info.downloadId, 0, 0, info.destPath.UTF8String, 2, (err.localizedDescription ?: @"Save failed").UTF8String);
    }
    [self.activeDownloads removeObjectForKey:@(task.taskIdentifier)];
    [self requestRedraw];
}

- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task didCompleteWithError:(NSError *)error {
    if (!error) return;
    HBDownloadTaskInfo *info = self.activeDownloads[@(task.taskIdentifier)];
    if (!info) return;
    hb_rs_download_progress(info.downloadId, 0, 0, info.destPath.UTF8String, 2, (error.localizedDescription ?: @"Download failed").UTF8String);
    [self.activeDownloads removeObjectForKey:@(task.taskIdentifier)];
    [self requestRedraw];
}

- (void)download:(WKDownload *)download decideDestinationUsingResponse:(NSURLResponse *)response suggestedFilename:(NSString *)suggestedFilename completionHandler:(void (^)(NSURL *))completionHandler {
    NSString *dest = uniquePathInDir(downloadsDirectory(), suggestedFilename);
    completionHandler([NSURL fileURLWithPath:dest]);
}

- (UIViewController *)documentInteractionControllerViewControllerForPreview:(UIDocumentInteractionController *)controller {
    return self;
}

// ---- Embedded AVPlayer (Holo Video Player) ----

- (void)setupRemoteMediaCommands {
    MPRemoteCommandCenter *cc = [MPRemoteCommandCenter sharedCommandCenter];
    [cc.togglePlayPauseCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(__unused MPRemoteCommandEvent *e) {
        [self playerTogglePlay];
        return MPRemoteCommandHandlerStatusSuccess;
    }];
    [cc.playCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(__unused MPRemoteCommandEvent *e) {
        if (self.avPlayer) [self.avPlayer play];
        return MPRemoteCommandHandlerStatusSuccess;
    }];
    [cc.pauseCommand addTargetWithHandler:^MPRemoteCommandHandlerStatus(__unused MPRemoteCommandEvent *e) {
        if (self.avPlayer) [self.avPlayer pause];
        return MPRemoteCommandHandlerStatusSuccess;
    }];
}

- (void)playerOpenUrl:(NSString *)srcUrl pageUrl:(NSString *)pageUrl title:(NSString *)title startMs:(int64_t)startMs {
    [self playerClose];
    NSURL *u = [srcUrl hasPrefix:@"/"] ? [NSURL fileURLWithPath:srcUrl] : [NSURL URLWithString:srcUrl];
    if (!u) {
        hb_rs_player_status(false, 0, 0, 0, 0, "Invalid video URL");
        [self requestRedraw];
        return;
    }

    [[AVAudioSession sharedInstance] setCategory:AVAudioSessionCategoryPlayback error:nil];
    [[AVAudioSession sharedInstance] setActive:YES error:nil];

    NSMutableDictionary *headers = [NSMutableDictionary dictionary];
    if (pageUrl.length > 0 && [pageUrl hasPrefix:@"http"]) {
        headers[@"Referer"] = pageUrl;
    }
    AVURLAsset *asset = [AVURLAsset URLAssetWithURL:u options:(headers.count ? @{@"AVURLAssetHTTPHeaderFieldsKey": headers} : nil)];
    AVPlayerItem *item = [AVPlayerItem playerItemWithAsset:asset];
    self.avPlayer = [AVPlayer playerWithPlayerItem:item];
    self.avTitle = title ?: @"Video";

    self.avPlayerLayer = [AVPlayerLayer playerLayerWithPlayer:self.avPlayer];
    self.avPlayerLayer.frame = self.videoContainer.bounds;
    self.avPlayerLayer.videoGravity = AVLayerVideoGravityResizeAspect;
    [self.videoContainer.layer addSublayer:self.avPlayerLayer];
    self.videoContainer.hidden = NO;
    [self setNeedsUpdateOfHomeIndicatorAutoHidden];

    if (startMs > 0) {
        [self.avPlayer seekToTime:CMTimeMake(startMs, 1000)];
    }
    [self.avPlayer play];

    [[NSNotificationCenter defaultCenter] addObserver:self
                                             selector:@selector(onAvPlayerEnded:)
                                                 name:AVPlayerItemDidPlayToEndTimeNotification
                                               object:item];

    __weak typeof(self) weakSelf = self;
    self.avTimeObserver = [self.avPlayer addPeriodicTimeObserverForInterval:CMTimeMake(250, 1000)
                                                                      queue:dispatch_get_main_queue()
                                                                 usingBlock:^(CMTime t) {
        HBRootViewController *s = weakSelf;
        if (!s || !s.avPlayer) return;
        AVPlayerItem *cur = s.avPlayer.currentItem;
        BOOL playing = s.avPlayer.rate > 0.01f;
        int64_t posMs = CMTIME_IS_NUMERIC(t) ? (int64_t)(CMTimeGetSeconds(t) * 1000.0) : 0;
        CMTime dur = cur.duration;
        int64_t durMs = (CMTIME_IS_NUMERIC(dur) && isfinite(CMTimeGetSeconds(dur))) ? (int64_t)(CMTimeGetSeconds(dur) * 1000.0) : 0;
        CGSize ps = cur.presentationSize;
        NSString *errStr = (cur.status == AVPlayerItemStatusFailed) ? (cur.error.localizedDescription ?: @"Playback error") : @"";
        hb_rs_player_status(playing, posMs, durMs, (uint32_t)MAX(0, ps.width), (uint32_t)MAX(0, ps.height), errStr.UTF8String);

        [MPNowPlayingInfoCenter defaultCenter].nowPlayingInfo = @{
            MPMediaItemPropertyTitle: s.avTitle ?: @"Holo Browser",
            MPMediaItemPropertyPlaybackDuration: @((double)durMs / 1000.0),
            MPNowPlayingInfoPropertyElapsedPlaybackTime: @((double)posMs / 1000.0),
            MPNowPlayingInfoPropertyPlaybackRate: @(playing ? s.avPlayer.rate : 0.0),
        };
        [s requestRedraw];
    }];
}

- (void)onAvPlayerEnded:(NSNotification *)note {
    hb_rs_player_completed();
    [self requestRedraw];
}

- (void)playerClose {
    if (self.avTimeObserver && self.avPlayer) {
        [self.avPlayer removeTimeObserver:self.avTimeObserver];
        self.avTimeObserver = nil;
    }
    [[NSNotificationCenter defaultCenter] removeObserver:self name:AVPlayerItemDidPlayToEndTimeNotification object:nil];
    [self.avPlayer pause];
    [self.avPlayerLayer removeFromSuperlayer];
    self.avPlayerLayer = nil;
    self.avPlayer = nil;
    self.videoContainer.hidden = YES;
    self.landscapeVideo = NO;
    [MPNowPlayingInfoCenter defaultCenter].nowPlayingInfo = nil;
    [self setNeedsUpdateOfHomeIndicatorAutoHidden];
    if (@available(iOS 16.0, *)) {
        [self setNeedsUpdateOfSupportedInterfaceOrientations];
    }
}

- (void)playerTogglePlay {
    if (!self.avPlayer) return;
    if (self.avPlayer.rate > 0.01f) [self.avPlayer pause];
    else [self.avPlayer play];
}

@end

// ---- SceneDelegate & AppDelegate ----

@interface HBSceneDelegate : UIResponder <UIWindowSceneDelegate>
@property (nonatomic, strong) UIWindow *window;
@end

static UIBackgroundTaskIdentifier gBackgroundTask;

static void endBackgroundTask(void) {
    if (gBackgroundTask == UIBackgroundTaskInvalid) return;
    UIBackgroundTaskIdentifier task = gBackgroundTask;
    gBackgroundTask = UIBackgroundTaskInvalid;
    [[UIApplication sharedApplication] endBackgroundTask:task];
}

// A link or file another app (or Files) opened with us
static void openIncomingURL(NSURL *url) {
    if (url.isFileURL && [url.pathExtension.lowercaseString isEqualToString:@"torrent"]) {
        // The original may only be readable right now, so keep a copy
        BOOL scoped = [url startAccessingSecurityScopedResource];
        NSString *name = [NSString stringWithFormat:@"%@.torrent", [NSUUID UUID].UUIDString];
        NSURL *copy = [NSURL fileURLWithPath:[NSTemporaryDirectory() stringByAppendingPathComponent:name]];
        NSError *err = nil;
        BOOL ok = [[NSFileManager defaultManager] copyItemAtURL:url toURL:copy error:&err];
        if (scoped) [url stopAccessingSecurityScopedResource];
        if (ok) hb_rs_open_torrent_file(copy.path.UTF8String);
        else hb_rs_toast("Couldn't read the .torrent file");
    } else {
        hb_rs_open_url(url.absoluteString.UTF8String);
    }
    [gRoot requestRedraw];
}

@implementation HBSceneDelegate

- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session options:(UISceneConnectionOptions *)opts {
    if (![scene isKindOfClass:[UIWindowScene class]]) return;
    UIWindowScene *ws = (UIWindowScene *)scene;
    self.window = [[UIWindow alloc] initWithWindowScene:ws];
    self.window.backgroundColor = [UIColor blackColor];
    self.window.rootViewController = [[HBRootViewController alloc] init];
    [self.window makeKeyAndVisible];

    UIOpenURLContext *ctx = opts.URLContexts.anyObject;
    if (ctx && ctx.URL) {
        NSURL *u = ctx.URL;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(250 * NSEC_PER_MSEC)), dispatch_get_main_queue(), ^{
            openIncomingURL(u);
        });
    }
}

- (void)scene:(UIScene *)scene openURLContexts:(NSSet<UIOpenURLContext *> *)URLContexts {
    UIOpenURLContext *ctx = URLContexts.anyObject;
    if (ctx && ctx.URL) {
        openIncomingURL(ctx.URL);
    }
}

- (void)sceneDidEnterBackground:(UIScene *)scene {
    // Time to stop torrents cleanly, or finish a video, before iOS freezes the app
    endBackgroundTask();
    gBackgroundTask = [[UIApplication sharedApplication] beginBackgroundTaskWithName:@"downloads" expirationHandler:^{
        endBackgroundTask();
    }];
    hb_rs_background();
}

- (void)sceneWillEnterForeground:(UIScene *)scene {
    endBackgroundTask();
    hb_rs_foreground();
    [gRoot requestRedraw];
}

@end

@interface HBAppDelegate : UIResponder <UIApplicationDelegate>
@end

@implementation HBAppDelegate

- (UISceneConfiguration *)application:(UIApplication *)app configurationForConnectingSceneSession:(UISceneSession *)session options:(UISceneConnectionOptions *)options {
    UISceneConfiguration *cfg = [[UISceneConfiguration alloc] initWithName:@"Default" sessionRole:session.role];
    cfg.delegateClass = [HBSceneDelegate class];
    return cfg;
}

@end

// ---- C FFI Entrypoints (Rust -> ObjC) ----

int hb_ios_main(int argc, char **argv) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil, NSStringFromClass([HBAppDelegate class]));
    }
}

void hb_host_request_redraw(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [gRoot requestRedraw];
    });
}

void hb_host_sync_webview_layout(bool visible, bool interactive, int32_t top_px, int32_t bottom_px) {
    [gRoot syncWebViewLayoutVisible:visible interactive:interactive topPx:top_px bottomPx:bottom_px];
}

void hb_host_create_webview(uint64_t tab_id, bool incognito, bool desktop, const char *url) {
    [gRoot createWebViewTabId:tab_id incognito:incognito desktop:desktop url:safeNSString(url)];
}

void hb_host_attach_popup_webview(uint64_t tab_id, uint64_t popup_token, bool incognito, bool desktop) {
    [gRoot attachPopupWebViewTabId:tab_id token:popup_token incognito:incognito desktop:desktop];
}

void hb_host_switch_webview(uint64_t tab_id) {
    [gRoot switchWebViewTabId:tab_id];
}

void hb_host_close_webview(uint64_t tab_id) {
    [gRoot closeWebViewTabId:tab_id];
}

void hb_host_load_url(uint64_t tab_id, const char *url) {
    [gRoot loadUrl:safeNSString(url) inTabId:tab_id];
}

void hb_host_go_back(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    if (t.webView.canGoBack) [t.webView goBack];
}

void hb_host_go_forward(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    if (t.webView.canGoForward) [t.webView goForward];
}

void hb_host_reload(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    [t.webView reload];
}

void hb_host_stop_loading(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    [t.webView stopLoading];
}

void hb_host_set_desktop_mode(uint64_t tab_id, bool enabled) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    if (!t || !t.webView) return;
    t.desktop = enabled;
    t.webView.customUserAgent = enabled ? kDesktopUA : nil;
    if (@available(iOS 13.0, *)) {
        t.webView.configuration.defaultWebpagePreferences.preferredContentMode =
            enabled ? WKContentModeDesktop : WKContentModeMobile;
    }
    [t.webView reload];
}

void hb_host_apply_web_settings(bool js, bool third_party_cookies, bool force_dark, bool do_not_track, bool adblock_enabled) {
    (void)third_party_cookies;
    (void)do_not_track;
    [gRoot applyWebSettingsJs:js forceDark:force_dark adblock:adblock_enabled];
}

void hb_host_capture_tab_thumb(uint64_t tab_id) {
    [gRoot captureTabThumb:tab_id];
}

void hb_host_show_url_input(bool show, const char *initial_text, bool select_all, int32_t top_px, int32_t height_px, int32_t left_px, int32_t right_px) {
    [gRoot showUrlInput:show text:safeNSString(initial_text) selectAll:select_all topPx:top_px heightPx:height_px leftPx:left_px rightPx:right_px];
}

void hb_host_show_find_input(bool show, const char *initial_text, int32_t top_px, int32_t height_px, int32_t left_px, int32_t right_px) {
    [gRoot showFindInput:show text:safeNSString(initial_text) topPx:top_px heightPx:height_px leftPx:left_px rightPx:right_px];
}

void hb_host_find_in_page(uint64_t tab_id, const char *query) {
    [gRoot findInTab:tab_id query:safeNSString(query)];
}

void hb_host_find_next(uint64_t tab_id, bool forward) {
    [gRoot findNextInTab:tab_id forward:forward];
}

void hb_host_clear_find(uint64_t tab_id) {
    [gRoot clearFindInTab:tab_id];
}

void hb_host_start_picker(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    if (!t || !t.webView || gRoot.pickerJs.length == 0) return;
    NSString *js = [NSString stringWithFormat:@"%@\nwindow.__jhPicker && window.__jhPicker.start();", gRoot.pickerJs];
    t.picking = YES;
    [t.webView evaluateJavaScript:js completionHandler:nil];
}

void hb_host_picker_bigger(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    [t.webView evaluateJavaScript:@"window.__jhPicker && window.__jhPicker.bigger();" completionHandler:nil];
}

void hb_host_picker_smaller(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    [t.webView evaluateJavaScript:@"window.__jhPicker && window.__jhPicker.smaller();" completionHandler:nil];
}

void hb_host_picker_commit(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    if (!t || !t.webView) return;
    [t.webView evaluateJavaScript:@"window.__jhPicker ? window.__jhPicker.selector() : ''" completionHandler:^(id res, NSError *err) {
        NSString *sel = (!err && [res isKindOfClass:[NSString class]]) ? res : @"";
        [t.webView evaluateJavaScript:@"window.__jhPicker && window.__jhPicker.stop();" completionHandler:nil];
        t.picking = NO;
        // Report an empty choice too, so the picker bar never stays up with the picker already off
        hb_rs_picker_committed(sel.UTF8String);
        [gRoot requestRedraw];
    }];
}

void hb_host_stop_picker(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    t.picking = NO;
    [t.webView evaluateJavaScript:@"window.__jhPicker && window.__jhPicker.stop();" completionHandler:nil];
}

void hb_host_inject_hide_css(uint64_t tab_id, const char *css) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    [gRoot injectHideCss:safeNSString(css) intoWebView:t.webView];
}

void hb_host_fetch_suggestions(const char *query, const char *engine_url) {
    NSString *q = safeNSString(query);
    NSString *eu = safeNSString(engine_url);
    NSURL *u = [NSURL URLWithString:eu];
    if (!u) return;
    [[[NSURLSession sharedSession] dataTaskWithURL:u completionHandler:^(NSData *data, __unused NSURLResponse *resp, NSError *err) {
        if (err || !data) return;
        NSString *body = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] ?: @"";
        dispatch_async(dispatch_get_main_queue(), ^{
            hb_rs_suggestions_loaded(q.UTF8String, body.UTF8String);
            [gRoot requestRedraw];
        });
    }] resume];
}

bool hb_host_fetch_url_sync(const char *url, uint8_t **out_data, size_t *out_len) {
    if (!url || !out_data || !out_len) return false;
    *out_data = NULL;
    *out_len = 0;
    NSURL *u = [NSURL URLWithString:safeNSString(url)];
    if (!u) return false;

    __block NSData *resultData = nil;
    __block BOOL ok = NO;
    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    NSMutableURLRequest *req = [NSMutableURLRequest requestWithURL:u cachePolicy:NSURLRequestReloadIgnoringLocalCacheData timeoutInterval:25.0];
    [[[NSURLSession sharedSession] dataTaskWithRequest:req completionHandler:^(NSData *data, NSURLResponse *resp, NSError *err) {
        NSInteger code = [resp isKindOfClass:[NSHTTPURLResponse class]] ? ((NSHTTPURLResponse *)resp).statusCode : 200;
        if (!err && data && code >= 200 && code < 300) {
            resultData = data;
            ok = YES;
        }
        dispatch_semaphore_signal(sem);
    }] resume];
    dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(30 * NSEC_PER_SEC)));

    if (!ok || !resultData) return false;
    uint8_t *buf = malloc(resultData.length + 1);
    if (!buf) return false;
    memcpy(buf, resultData.bytes, resultData.length);
    buf[resultData.length] = 0;
    *out_data = buf;
    *out_len = resultData.length;
    return true;
}

void hb_host_free_bytes(uint8_t *ptr) {
    free(ptr);
}

void hb_host_install_content_blockers(const char *const *jsons, size_t count, bool enabled) {
    NSMutableArray<NSString *> *arr = [NSMutableArray arrayWithCapacity:count];
    for (size_t i = 0; i < count; i++) {
        if (jsons[i]) [arr addObject:safeNSString(jsons[i])];
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        [gRoot installContentBlockers:arr enabled:enabled];
    });
}

void hb_host_start_download(uint64_t id, const char *url, const char *filename, const char *mime, uint64_t blob_token) {
    (void)blob_token;
    [gRoot startDownloadId:id url:safeNSString(url) filename:safeNSString(filename) mime:safeNSString(mime)];
}

void hb_host_open_download(const char *path, const char *mime) {
    (void)mime;
    NSString *p = safeNSString(path);
    if (p.length == 0 || ![[NSFileManager defaultManager] fileExistsAtPath:p]) {
        hb_rs_toast("File not found");
        return;
    }
    NSURL *u = [NSURL fileURLWithPath:p];
    gRoot.docController = [UIDocumentInteractionController interactionControllerWithURL:u];
    gRoot.docController.delegate = gRoot;
    if (![gRoot.docController presentPreviewAnimated:YES]) {
        UIActivityViewController *avc = [[UIActivityViewController alloc] initWithActivityItems:@[u] applicationActivities:nil];
        avc.popoverPresentationController.sourceView = gRoot.view;
        [gRoot presentViewController:avc animated:YES completion:nil];
    }
}

const char *hb_host_downloads_dir(void) {
    static NSString *dir;
    dir = downloadsDirectory();
    return dir.UTF8String;
}

void hb_host_set_keep_awake(bool on) {
    [UIApplication sharedApplication].idleTimerDisabled = on;
}

void hb_host_background_done(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        endBackgroundTask();
    });
}

// Video links the page itself shows, the one nearest the middle of the screen first
static NSString *const kPageVideosJS = @"\
const out = [];\n\
const add = (u) => { if (typeof u === 'string' && /^https?:/i.test(u) && !out.includes(u)) out.push(u); };\n\
const far = (el) => {\n\
  const r = el.getBoundingClientRect();\n\
  return r.width > 0 && r.height > 0 ? Math.abs((r.top + r.bottom - innerHeight) / 2) : 1e9;\n\
};\n\
const players = [...document.querySelectorAll('shreddit-player, shreddit-player-2, video')];\n\
players.sort((a, b) => far(a) - far(b));\n\
for (const p of players.slice(0, 2)) {\n\
  add(p.tagName === 'VIDEO' ? p.currentSrc || p.src : p.getAttribute('src'));\n\
}\n\
const og = document.querySelector('meta[property=\"og:video:secure_url\"], meta[property=\"og:video\"]');\n\
if (og && /\\.(mp4|m4v|mov|m3u8)(\\?|$)/i.test(og.content)) add(og.content);\n\
return out;";

// Collects what yt-dlp may need from the open page: its cookies, browser name and video links.
// They stay on the phone and only go to the sites they belong to.
void hb_host_page_context(uint64_t token, const char *page_url) {
    NSString *page = safeNSString(page_url);
    HBTab *tab = gRoot.tabs[@(gRoot.activeTabId)];
    WKWebView *web = tab.webView;
    BOOL open = web && [web.URL.absoluteString isEqualToString:page];
    NSMutableDictionary *ctx = [@{@"cookies": @[], @"links": @[], @"ua": @"", @"title": (open ? web.title : nil) ?: @""} mutableCopy];
    __block BOOL sent = NO;
    void (^finish)(void) = ^{
        if (sent) return;
        sent = YES;
        NSData *d = [NSJSONSerialization dataWithJSONObject:ctx options:0 error:nil];
        NSString *s = d ? [[NSString alloc] initWithData:d encoding:NSUTF8StringEncoding] : @"{}";
        hb_rs_page_context(token, s.UTF8String);
    };
    // A page that is stuck must not hold up the download
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC), dispatch_get_main_queue(), finish);

    dispatch_group_t all = dispatch_group_create();
    WKWebsiteDataStore *store = open ? web.configuration.websiteDataStore : [WKWebsiteDataStore defaultDataStore];
    dispatch_group_enter(all);
    [store.httpCookieStore getAllCookies:^(NSArray<NSHTTPCookie *> *cookies) {
        NSMutableArray *list = [NSMutableArray array];
        for (NSHTTPCookie *c in cookies) {
            [list addObject:@[c.domain, c.path, @(c.secure), @((int64_t)c.expiresDate.timeIntervalSince1970), c.name, c.value]];
        }
        ctx[@"cookies"] = list;
        dispatch_group_leave(all);
    }];
    if (open) {
        dispatch_group_enter(all);
        [web evaluateJavaScript:@"navigator.userAgent" completionHandler:^(id r, __unused NSError *e) {
            if ([r isKindOfClass:[NSString class]]) ctx[@"ua"] = r;
            dispatch_group_leave(all);
        }];
        dispatch_group_enter(all);
        [web callAsyncJavaScript:kPageVideosJS arguments:nil inFrame:nil inContentWorld:WKContentWorld.defaultClientWorld
               completionHandler:^(id r, __unused NSError *e) {
            if ([r isKindOfClass:[NSArray class]] && [NSJSONSerialization isValidJSONObject:r]) ctx[@"links"] = r;
            dispatch_group_leave(all);
        }];
    }
    dispatch_group_notify(all, dispatch_get_main_queue(), finish);
}

void hb_host_share_text(const char *text) {
    NSString *s = safeNSString(text);
    if (s.length == 0) return;
    id item = ([s hasPrefix:@"http://"] || [s hasPrefix:@"https://"]) ? ([NSURL URLWithString:s] ?: s) : s;
    UIActivityViewController *avc = [[UIActivityViewController alloc] initWithActivityItems:@[item] applicationActivities:nil];
    avc.popoverPresentationController.sourceView = gRoot.view;
    [gRoot presentViewController:avc animated:YES completion:nil];
}

void hb_host_copy_text(const char *text) {
    [UIPasteboard generalPasteboard].string = safeNSString(text);
}

void hb_host_clear_data(bool cache, bool cookies) {
    NSMutableSet<NSString *> *types = [NSMutableSet set];
    if (cache) {
        [types addObject:WKWebsiteDataTypeDiskCache];
        [types addObject:WKWebsiteDataTypeMemoryCache];
        [types addObject:WKWebsiteDataTypeOfflineWebApplicationCache];
    }
    if (cookies) {
        [types addObject:WKWebsiteDataTypeCookies];
        [types addObject:WKWebsiteDataTypeLocalStorage];
        [types addObject:WKWebsiteDataTypeSessionStorage];
        [types addObject:WKWebsiteDataTypeIndexedDBDatabases];
    }
    if (types.count > 0) {
        [[WKWebsiteDataStore defaultDataStore] removeDataOfTypes:types
                                                   modifiedSince:[NSDate dateWithTimeIntervalSince1970:0]
                                               completionHandler:^{}];
    }
}

void hb_host_show_prompt_dialog(int32_t kind, const char *title, const char *hint1, const char *val1, const char *hint2, const char *val2) {
    NSString *t = safeNSString(title);
    NSString *h1 = safeNSString(hint1);
    NSString *v1 = safeNSString(val1);
    NSString *h2 = safeNSString(hint2);
    NSString *v2 = safeNSString(val2);

    UIAlertController *ac = [UIAlertController alertControllerWithTitle:t message:nil preferredStyle:UIAlertControllerStyleAlert];
    [ac addTextFieldWithConfigurationHandler:^(UITextField *tf) {
        tf.placeholder = h1;
        tf.text = v1;
        tf.autocorrectionType = UITextAutocorrectionTypeNo;
        tf.autocapitalizationType = UITextAutocapitalizationTypeNone;
    }];
    if (h2.length > 0 || v2.length > 0) {
        [ac addTextFieldWithConfigurationHandler:^(UITextField *tf) {
            tf.placeholder = h2;
            tf.text = v2;
            tf.autocorrectionType = UITextAutocorrectionTypeNo;
            tf.autocapitalizationType = UITextAutocapitalizationTypeNone;
        }];
    }
    [ac addAction:[UIAlertAction actionWithTitle:@"Cancel" style:UIAlertActionStyleCancel handler:nil]];
    [ac addAction:[UIAlertAction actionWithTitle:@"OK" style:UIAlertActionStyleDefault handler:^(__unused UIAlertAction *act) {
        NSString *a = ac.textFields.count > 0 ? (ac.textFields[0].text ?: @"") : @"";
        NSString *b = ac.textFields.count > 1 ? (ac.textFields[1].text ?: @"") : @"";
        hb_rs_dialog_result(kind, a.UTF8String, b.UTF8String);
        [gRoot requestRedraw];
    }]];
    [gRoot presentViewController:ac animated:YES completion:nil];
}

void hb_host_video_cmd(uint64_t tab_id, const char *cmd_json) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    if (!t || !t.webView) return;
    NSString *js = [NSString stringWithFormat:@"window.__jhVideo && window.__jhVideo.handle(%@);", safeNSString(cmd_json)];
    [t.webView evaluateJavaScript:js completionHandler:nil];
}

void hb_host_player_open(const char *source_url, const char *page_url, const char *title, int64_t start_ms) {
    [gRoot playerOpenUrl:safeNSString(source_url) pageUrl:safeNSString(page_url) title:safeNSString(title) startMs:start_ms];
}

void hb_host_player_close(void) {
    [gRoot playerClose];
}

void hb_host_player_toggle_play(void) {
    [gRoot playerTogglePlay];
}

void hb_host_player_replay(void) {
    if (!gRoot.avPlayer) return;
    [gRoot.avPlayer seekToTime:kCMTimeZero];
    [gRoot.avPlayer play];
}

void hb_host_player_seek_to(int64_t pos_ms) {
    if (!gRoot.avPlayer) return;
    [gRoot.avPlayer seekToTime:CMTimeMake(MAX(0, pos_ms), 1000) toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero];
}

void hb_host_player_set_speed(float speed) {
    if (!gRoot.avPlayer) return;
    gRoot.avPlayer.rate = MAX(0.25f, MIN(4.0f, speed));
}

void hb_host_player_set_brightness(float v) {
    [UIScreen mainScreen].brightness = MAX(0.0f, MIN(1.0f, v));
}

void hb_host_player_set_volume(float v) {
    if (!gRoot.avPlayer) return;
    gRoot.avPlayer.volume = MAX(0.0f, MIN(1.0f, v));
}

void hb_host_player_toggle_rotate(void) {
    gRoot.landscapeVideo = !gRoot.landscapeVideo;
    if (@available(iOS 16.0, *)) {
        [gRoot setNeedsUpdateOfSupportedInterfaceOrientations];
        UIWindowScene *ws = gRoot.view.window.windowScene;
        if (ws) {
            UIInterfaceOrientationMask mask = gRoot.landscapeVideo
                ? UIInterfaceOrientationMaskLandscapeRight
                : UIInterfaceOrientationMaskPortrait;
            UIWindowSceneGeometryPreferencesIOS *prefs = [[UIWindowSceneGeometryPreferencesIOS alloc] initWithInterfaceOrientations:mask];
            [ws requestGeometryUpdateWithPreferences:prefs errorHandler:^(NSError *err) {
                (void)err;
            }];
        }
    }
}

void hb_host_exit_web_fullscreen(uint64_t tab_id) {
    HBTab *t = gRoot.tabs[@(tab_id)];
    [t.webView evaluateJavaScript:@"window.__jhVideo && window.__jhVideo.handle({cmd:'exit'});" completionHandler:nil];
}
