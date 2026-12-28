#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <UIKit/UIKit.h>
#import <simd/simd.h>

#import "hb_bridge.h"

static NSString *const kHBMetalShaderSource = @"\
#include <metal_stdlib>\n\
using namespace metal;\n\
\n\
struct HBInstance {\n\
    float4 rect;\n\
    float4 color;\n\
    float4 uv;\n\
    float4 params;\n\
    float4 extra;\n\
};\n\
\n\
struct VOut {\n\
    float4 pos [[position]];\n\
    float2 local;\n\
    float2 uv;\n\
    float4 color [[flat]];\n\
    float4 params [[flat]];\n\
    float4 extra [[flat]];\n\
    float2 size [[flat]];\n\
};\n\
\n\
vertex VOut hb_vs(\n\
    uint vid [[vertex_id]],\n\
    uint iid [[instance_id]],\n\
    const device HBInstance *insts [[buffer(0)]],\n\
    constant float2 &u_screen [[buffer(1)]]\n\
) {\n\
    HBInstance inst = insts[iid];\n\
    float2 c = float2(float(vid & 1u), float(vid >> 1u));\n\
    float2 p = inst.rect.xy + c * inst.rect.zw;\n\
    VOut o;\n\
    o.pos = float4(p.x / u_screen.x * 2.0 - 1.0, 1.0 - p.y / u_screen.y * 2.0, 0.0, 1.0);\n\
    o.local = c * inst.rect.zw;\n\
    o.uv = mix(inst.uv.xy, inst.uv.zw, c);\n\
    o.color = inst.color;\n\
    o.params = inst.params;\n\
    o.extra = inst.extra;\n\
    o.size = inst.rect.zw;\n\
    return o;\n\
}\n\
\n\
static inline float sd_round_rect(float2 p, float2 half_size, float r) {\n\
    r = min(r, min(half_size.x, half_size.y));\n\
    float2 q = abs(p) - half_size + r;\n\
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;\n\
}\n\
\n\
fragment float4 hb_fs(\n\
    VOut in [[stage_in]],\n\
    texture2d<float> u_icons [[texture(0)]],\n\
    texture2d<float> u_glyphs [[texture(1)]],\n\
    sampler s [[sampler(0)]]\n\
) {\n\
    float2 half_size = in.size * 0.5;\n\
    float2 p = in.local - half_size;\n\
    float kind = in.params.w;\n\
    if (kind > 1.5) {\n\
        return in.color * u_glyphs.sample(s, in.uv).r;\n\
    }\n\
    if (kind > 0.5) {\n\
        float4 c = u_icons.sample(s, in.uv) * in.color.a;\n\
        if (in.extra.x > 0.0) {\n\
            c *= clamp(0.5 - sd_round_rect(p, half_size, in.extra.x), 0.0, 1.0);\n\
        }\n\
        return c;\n\
    }\n\
    float d = sd_round_rect(p, half_size, in.params.x);\n\
    float soft = in.params.z;\n\
    float a = soft > 0.0 ? 1.0 - smoothstep(-soft, 0.0, d) : clamp(0.5 - d, 0.0, 1.0);\n\
    if (in.params.y > 0.0) {\n\
        a *= clamp(0.5 + d + in.params.y, 0.0, 1.0);\n\
    }\n\
    return in.color * a;\n\
}\n";

@interface HBMetalView : UIView
@property (nonatomic, assign) BOOL webInteractive;
@property (nonatomic, assign) CGFloat webTopPt;
@property (nonatomic, assign) CGFloat webBottomPt;
@property (nonatomic, strong, readonly) CAMetalLayer *metalLayer;
@end

static id<MTLDevice> gDevice = nil;
static id<MTLCommandQueue> gQueue = nil;
static id<MTLRenderPipelineState> gPipeline = nil;
static id<MTLSamplerState> gSampler = nil;
static id<MTLTexture> gIconsTex = nil;
static id<MTLTexture> gGlyphsTex = nil;
static id<MTLBuffer> gInstanceBuf = nil;
static NSUInteger gInstanceBufCap = 0;
static __weak HBMetalView *gMetalView = nil;

static id<MTLTexture> makeTexture(MTLPixelFormat fmt, uint32_t w, uint32_t h) {
    MTLTextureDescriptor *desc = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:fmt
                                                                                    width:w
                                                                                   height:h
                                                                                mipmapped:NO];
    desc.usage = MTLTextureUsageShaderRead;
    desc.storageMode = MTLStorageModeShared;
    id<MTLTexture> tex = [gDevice newTextureWithDescriptor:desc];
    // Zero-initialize texture to avoid garbage pixels on first frame.
    NSUInteger bpp = (fmt == MTLPixelFormatR8Unorm) ? 1 : 4;
    NSUInteger rowBytes = (NSUInteger)w * bpp;
    void *zeros = calloc(h, rowBytes);
    if (zeros && tex) {
        [tex replaceRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:0 withBytes:zeros bytesPerRow:rowBytes];
        free(zeros);
    }
    return tex;
}

static void ensureMetalDevice(void) {
    if (gDevice) return;
    gDevice = MTLCreateSystemDefaultDevice();
    gQueue = [gDevice newCommandQueue];

    NSError *err = nil;
    id<MTLLibrary> lib = [gDevice newLibraryWithSource:kHBMetalShaderSource options:nil error:&err];
    if (!lib) {
        NSLog(@"HBMetal: shader compile error: %@", err);
        return;
    }

    MTLRenderPipelineDescriptor *pdesc = [[MTLRenderPipelineDescriptor alloc] init];
    pdesc.vertexFunction = [lib newFunctionWithName:@"hb_vs"];
    pdesc.fragmentFunction = [lib newFunctionWithName:@"hb_fs"];
    MTLRenderPipelineColorAttachmentDescriptor *att = pdesc.colorAttachments[0];
    att.pixelFormat = MTLPixelFormatBGRA8Unorm;
    att.blendingEnabled = YES;
    att.rgbBlendOperation = MTLBlendOperationAdd;
    att.alphaBlendOperation = MTLBlendOperationAdd;
    att.sourceRGBBlendFactor = MTLBlendFactorOne;
    att.destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
    att.sourceAlphaBlendFactor = MTLBlendFactorOne;
    att.destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;

    gPipeline = [gDevice newRenderPipelineStateWithDescriptor:pdesc error:&err];
    if (!gPipeline) {
        NSLog(@"HBMetal: pipeline error: %@", err);
    }

    MTLSamplerDescriptor *sdesc = [[MTLSamplerDescriptor alloc] init];
    sdesc.minFilter = MTLSamplerMinMagFilterLinear;
    sdesc.magFilter = MTLSamplerMinMagFilterLinear;
    sdesc.sAddressMode = MTLSamplerAddressModeClampToEdge;
    sdesc.tAddressMode = MTLSamplerAddressModeClampToEdge;
    gSampler = [gDevice newSamplerStateWithDescriptor:sdesc];
}

@implementation HBMetalView

+ (Class)layerClass {
    return [CAMetalLayer class];
}

- (CAMetalLayer *)metalLayer {
    return (CAMetalLayer *)self.layer;
}

- (instancetype)initWithFrame:(CGRect)frame {
    self = [super initWithFrame:frame];
    if (self) {
        ensureMetalDevice();
        self.opaque = NO;
        self.backgroundColor = [UIColor clearColor];
        self.multipleTouchEnabled = NO;
        CAMetalLayer *ml = self.metalLayer;
        ml.device = gDevice;
        ml.pixelFormat = MTLPixelFormatBGRA8Unorm;
        ml.opaque = NO;
        ml.framebufferOnly = YES;
        ml.contentsScale = [UIScreen mainScreen].scale;
        gMetalView = self;
    }
    return self;
}

- (void)layoutSubviews {
    [super layoutSubviews];
    CGFloat scale = self.window.screen.scale ?: [UIScreen mainScreen].scale;
    self.contentScaleFactor = scale;
    CAMetalLayer *ml = self.metalLayer;
    ml.contentsScale = scale;
    CGSize sz = self.bounds.size;
    if (sz.width > 0 && sz.height > 0) {
        ml.drawableSize = CGSizeMake(round(sz.width * scale), round(sz.height * scale));
    }
}

- (UIView *)hitTest:(CGPoint)point withEvent:(UIEvent *)event {
    if (!self.userInteractionEnabled || self.hidden || self.alpha < 0.01) return nil;
    if (![self pointInside:point withEvent:event]) return nil;
    if (self.webInteractive) {
        CGFloat h = self.bounds.size.height;
        if (point.y >= self.webTopPt && point.y <= (h - self.webBottomPt)) {
            return nil; // Pass touches directly through to WKWebView!
        }
    }
    return self;
}

- (void)sendTouch:(int32_t)kind touches:(NSSet<UITouch *> *)touches {
    UITouch *t = [touches anyObject];
    if (!t) return;
    CGPoint p = [t locationInView:self];
    CGFloat scale = self.contentScaleFactor ?: [UIScreen mainScreen].scale;
    hb_rs_touch(kind, (float)(p.x * scale), (float)(p.y * scale));
}

- (void)touchesBegan:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    [self sendTouch:0 touches:touches];
}

- (void)touchesMoved:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    [self sendTouch:1 touches:touches];
}

- (void)touchesEnded:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    [self sendTouch:2 touches:touches];
}

- (void)touchesCancelled:(NSSet<UITouch *> *)touches withEvent:(UIEvent *)event {
    [self sendTouch:3 touches:touches];
}

@end

void hb_metal_attach_view(HBMetalView *view) {
    gMetalView = view;
}

void hb_metal_init(uint32_t icons_w, uint32_t icons_h, uint32_t glyphs_w, uint32_t glyphs_h) {
    ensureMetalDevice();
    gIconsTex = makeTexture(MTLPixelFormatRGBA8Unorm, icons_w, icons_h);
    gGlyphsTex = makeTexture(MTLPixelFormatR8Unorm, glyphs_w, glyphs_h);
}

void hb_metal_upload_icons(uint32_t x, uint32_t y, uint32_t w, uint32_t h, const uint8_t *rgba) {
    if (!gIconsTex || !rgba || w == 0 || h == 0) return;
    if (x + w > gIconsTex.width || y + h > gIconsTex.height) return;
    [gIconsTex replaceRegion:MTLRegionMake2D(x, y, w, h)
                 mipmapLevel:0
                   withBytes:rgba
                 bytesPerRow:(NSUInteger)w * 4];
}

void hb_metal_grow_icons(uint32_t w, uint32_t old_h, uint32_t new_h) {
    ensureMetalDevice();
    id<MTLTexture> oldTex = gIconsTex;
    id<MTLTexture> newTex = makeTexture(MTLPixelFormatRGBA8Unorm, w, new_h);
    if (oldTex && newTex && old_h > 0) {
        id<MTLCommandBuffer> cb = [gQueue commandBuffer];
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit copyFromTexture:oldTex
                  sourceSlice:0
                  sourceLevel:0
                 sourceOrigin:MTLOriginMake(0, 0, 0)
                   sourceSize:MTLSizeMake(MIN(w, (uint32_t)oldTex.width), MIN(old_h, (uint32_t)oldTex.height), 1)
                    toTexture:newTex
             destinationSlice:0
             destinationLevel:0
            destinationOrigin:MTLOriginMake(0, 0, 0)];
        [blit endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
    }
    gIconsTex = newTex;
}

void hb_metal_upload_glyphs(uint32_t x, uint32_t y, uint32_t w, uint32_t h, const uint8_t *r8) {
    if (!gGlyphsTex || !r8 || w == 0 || h == 0) return;
    if (x + w > gGlyphsTex.width || y + h > gGlyphsTex.height) return;
    [gGlyphsTex replaceRegion:MTLRegionMake2D(x, y, w, h)
                  mipmapLevel:0
                    withBytes:r8
                  bytesPerRow:(NSUInteger)w];
}

void hb_metal_draw(const uint8_t *instances, uint32_t count, float screen_w, float screen_h, bool clear) {
    HBMetalView *view = gMetalView;
    if (!view || !gDevice || !gQueue || !gPipeline || screen_w <= 0 || screen_h <= 0) return;
    if ([UIApplication sharedApplication].applicationState == UIApplicationStateBackground) return;

    @autoreleasepool {
        CAMetalLayer *ml = view.metalLayer;
        if (ml.drawableSize.width < 1 || ml.drawableSize.height < 1) return;
        id<CAMetalDrawable> drawable = [ml nextDrawable];
        if (!drawable) return;

        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = drawable.texture;
        pass.colorAttachments[0].loadAction = clear ? MTLLoadActionClear : MTLLoadActionLoad;
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0.0, 0.0, 0.0, 0.0);
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;

        id<MTLCommandBuffer> cb = [gQueue commandBuffer];
        id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:pass];

        if (count > 0 && instances != NULL) {
            NSUInteger needed = (NSUInteger)count * 80;
            if (!gInstanceBuf || gInstanceBufCap < needed) {
                NSUInteger cap = MAX(needed, (NSUInteger)65536);
                gInstanceBuf = [gDevice newBufferWithLength:cap options:MTLResourceStorageModeShared];
                gInstanceBufCap = cap;
            }
            memcpy(gInstanceBuf.contents, instances, needed);

            simd_float2 scr = simd_make_float2(screen_w, screen_h);
            [enc setRenderPipelineState:gPipeline];
            [enc setVertexBuffer:gInstanceBuf offset:0 atIndex:0];
            [enc setVertexBytes:&scr length:sizeof(scr) atIndex:1];
            [enc setFragmentTexture:gIconsTex atIndex:0];
            [enc setFragmentTexture:gGlyphsTex atIndex:1];
            [enc setFragmentSamplerState:gSampler atIndex:0];
            [enc drawPrimitives:MTLPrimitiveTypeTriangleStrip
                    vertexStart:0
                    vertexCount:4
                  instanceCount:count];
        }

        [enc endEncoding];
        [cb presentDrawable:drawable];
        [cb commit];
    }
}
