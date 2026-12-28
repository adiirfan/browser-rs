// Runs yt-dlp inside the app: iOS doesn't allow starting other programs, so Python lives in this
// framework, which the browser only loads when a video is first asked for.
#import <AVFoundation/AVFoundation.h>
#import <CommonCrypto/CommonCryptor.h>
#import <Foundation/Foundation.h>
#import <JavaScriptCore/JavaScriptCore.h>
#import <Python/Python.h>

#include "holo_ytdlp.h"

static HoloYtHost gHost;

// eval_js(code) -> (printed text, error). YouTube makes players solve a script puzzle.
static PyObject *eval_js(PyObject *self, PyObject *args) {
    const char *src;
    Py_ssize_t len;
    if (!PyArg_ParseTuple(args, "s#", &src, &len)) return NULL;
    NSMutableString *out = [NSMutableString string];
    __block NSString *err = @"";
    Py_BEGIN_ALLOW_THREADS
    @autoreleasepool {
        NSString *code = [[NSString alloc] initWithBytes:src length:(NSUInteger)len encoding:NSUTF8StringEncoding];
        JSContext *ctx = [[JSContext alloc] init];
        ctx.exceptionHandler = ^(__unused JSContext *c, JSValue *x) {
            if (!err.length) err = [x toString] ?: @"script error";
        };
        ctx[@"console"] = @{};
        ctx[@"console"][@"log"] = ^{
            NSMutableArray *parts = [NSMutableArray array];
            for (JSValue *v in [JSContext currentArguments]) [parts addObject:[v toString] ?: @""];
            [out appendFormat:@"%@\n", [parts componentsJoinedByString:@" "]];
        };
        [ctx evaluateScript:code ?: @""];
    }
    Py_END_ALLOW_THREADS
    return Py_BuildValue("ss", out.UTF8String, err.UTF8String);
}

// aes_cbc(data, key, iv) -> bytes. Many streams are scrambled; doing this in Python takes minutes.
static PyObject *aes_cbc(PyObject *self, PyObject *args) {
    Py_buffer data, key, iv;
    if (!PyArg_ParseTuple(args, "y*y*y*", &data, &key, &iv)) return NULL;
    PyObject *out = NULL;
    BOOL keyOk = key.len == 16 || key.len == 24 || key.len == 32;
    if (iv.len != 16 || !keyOk || data.len % 16 != 0) {
        PyErr_SetString(PyExc_ValueError, "bad AES input");
    } else if ((out = PyBytes_FromStringAndSize(NULL, data.len))) {
        size_t moved = 0;
        CCCryptorStatus st;
        void *dst = PyBytes_AS_STRING(out);
        Py_BEGIN_ALLOW_THREADS
        st = CCCrypt(kCCDecrypt, kCCAlgorithmAES, 0, key.buf, (size_t)key.len, iv.buf,
                     data.buf, (size_t)data.len, dst, (size_t)data.len, &moved);
        Py_END_ALLOW_THREADS
        if (st != kCCSuccess || (Py_ssize_t)moved != data.len) {
            Py_CLEAR(out);
            PyErr_SetString(PyExc_ValueError, "AES failed");
        }
    }
    PyBuffer_Release(&data);
    PyBuffer_Release(&key);
    PyBuffer_Release(&iv);
    return out;
}

static NSArray<NSString *> *stringList(PyObject *seq) {
    NSMutableArray *out = [NSMutableArray array];
    Py_ssize_t n = PyList_Check(seq) ? PyList_GET_SIZE(seq) : 0;
    for (Py_ssize_t i = 0; i < n; i++) {
        const char *s = PyUnicode_AsUTF8(PyList_GET_ITEM(seq, i));
        if (!s) return nil;
        [out addObject:@(s)];
    }
    return out;
}

// repack([paths], out) -> error text, empty when it worked
static PyObject *repack(PyObject *self, PyObject *args) {
    PyObject *list;
    const char *out;
    if (!PyArg_ParseTuple(args, "Os", &list, &out)) return NULL;
    NSArray<NSString *> *paths = stringList(list);
    if (!paths) return NULL;
    char *err = NULL;
    Py_BEGIN_ALLOW_THREADS
    const char *in[8];
    size_t n = MIN(paths.count, (NSUInteger)8);
    for (size_t i = 0; i < n; i++) in[i] = paths[i].fileSystemRepresentation;
    err = gHost.repack(in, n, out);
    Py_END_ALLOW_THREADS
    PyObject *r = PyUnicode_DecodeUTF8(err ?: "", (Py_ssize_t)strlen(err ?: ""), "replace");
    free(err);
    return r;
}

// join([paths], out, seconds) -> error text. Puts separate picture and sound files together.
// YouTube's files claim to be twice as long as they are, so the real length is passed in.
static PyObject *join_tracks(PyObject *self, PyObject *args) {
    PyObject *list;
    const char *out;
    double seconds;
    if (!PyArg_ParseTuple(args, "Osd", &list, &out, &seconds)) return NULL;
    NSArray<NSString *> *paths = stringList(list);
    if (!paths) return NULL;
    __block NSString *err = @"";
    Py_BEGIN_ALLOW_THREADS
    @autoreleasepool {
        AVMutableComposition *whole = [AVMutableComposition composition];
        BOOL picture = NO;
        for (NSString *path in paths) {
            AVURLAsset *asset = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:path]
                                                    options:@{AVURLAssetPreferPreciseDurationAndTimingKey: @YES}];
            NSUInteger used = 0;
            for (AVAssetTrack *t in asset.tracks) {
                BOOL video = [t.mediaType isEqualToString:AVMediaTypeVideo];
                if (!video && ![t.mediaType isEqualToString:AVMediaTypeAudio]) continue;
                CMTimeRange r = t.timeRange;
                if (seconds > 0 && CMTimeGetSeconds(r.duration) > seconds + 1) r.duration = CMTimeMakeWithSeconds(seconds, 90000);
                AVMutableCompositionTrack *to = [whole addMutableTrackWithMediaType:t.mediaType
                                                                   preferredTrackID:kCMPersistentTrackID_Invalid];
                NSError *e = nil;
                if (![to insertTimeRange:r ofTrack:t atTime:r.start error:&e]) err = e.localizedDescription ?: @"couldn't join";
                if (video) to.preferredTransform = t.preferredTransform;
                picture |= video;
                used++;
            }
            if (!used) err = @"a downloaded part has no picture or sound";
        }
        if (!err.length) {
            AVAssetExportSession *x = [[AVAssetExportSession alloc] initWithAsset:whole presetName:AVAssetExportPresetPassthrough];
            x.outputURL = [NSURL fileURLWithPath:@(out)];
            x.outputFileType = picture ? AVFileTypeMPEG4 : AVFileTypeAppleM4A;
            dispatch_semaphore_t done = dispatch_semaphore_create(0);
            if (!x) {
                err = @"couldn't join";
            } else {
                [x exportAsynchronouslyWithCompletionHandler:^{
                    if (x.status != AVAssetExportSessionStatusCompleted) err = x.error.localizedDescription ?: @"couldn't join";
                    dispatch_semaphore_signal(done);
                }];
                dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
            }
        }
    }
    Py_END_ALLOW_THREADS
    return PyUnicode_FromString(err.UTF8String);
}

// playable(path, wants_picture) -> 1 when this iPhone can show the file, 0 when not,
// -1 when a picture was wanted and there is none
static PyObject *playable(PyObject *self, PyObject *args) {
    const char *path;
    int wantsPicture;
    if (!PyArg_ParseTuple(args, "sp", &path, &wantsPicture)) return NULL;
    int ok = 0;
    Py_BEGIN_ALLOW_THREADS
    @autoreleasepool {
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:@(path)] options:nil];
        ok = asset.playable && asset.tracks.count > 0 && CMTimeGetSeconds(asset.duration) > 0.1;
        NSArray<AVAssetTrack *> *pictures = [asset tracksWithMediaType:AVMediaTypeVideo];
        for (AVAssetTrack *t in pictures) ok = ok && t.decodable;
        if (ok && wantsPicture && !pictures.count) ok = -1;
    }
    Py_END_ALLOW_THREADS
    return PyLong_FromLong(ok);
}

static PyObject *event(PyObject *self, PyObject *args) {
    const char *json;
    if (!PyArg_ParseTuple(args, "s", &json)) return NULL;
    Py_BEGIN_ALLOW_THREADS
    gHost.event(json);
    Py_END_ALLOW_THREADS
    Py_RETURN_NONE;
}

static PyMethodDef kMethods[] = {
    {"eval_js", eval_js, METH_VARARGS, NULL},
    {"aes_cbc", aes_cbc, METH_VARARGS, NULL},
    {"repack", repack, METH_VARARGS, NULL},
    {"join", join_tracks, METH_VARARGS, NULL},
    {"playable", playable, METH_VARARGS, NULL},
    {"event", event, METH_VARARGS, NULL},
    {NULL, NULL, 0, NULL},
};
static struct PyModuleDef kModule = {PyModuleDef_HEAD_INIT, "_holo", NULL, -1, kMethods, NULL, NULL, NULL, NULL};

static PyObject *initModule(void) {
    return PyModule_Create(&kModule);
}

static BOOL startPython(NSString *bundle, NSString *work) {
    NSFileManager *fm = [NSFileManager defaultManager];
    // Leftovers of downloads that were cut off
    [fm removeItemAtPath:[work stringByAppendingPathComponent:@"jobs"] error:nil];
    [fm createDirectoryAtPath:work withIntermediateDirectories:YES attributes:nil error:nil];
    NSString *lib = [bundle stringByAppendingPathComponent:@"ytdlp"];
    setenv("SSL_CERT_FILE", [lib stringByAppendingPathComponent:@"cacert.pem"].fileSystemRepresentation, 1);
    setenv("HOLO_YTDLP_WORK", work.fileSystemRepresentation, 1);

    PyImport_AppendInittab("_holo", initModule);
    PyPreConfig pre;
    PyPreConfig_InitIsolatedConfig(&pre);
    pre.utf8_mode = 1;
    PyStatus st = Py_PreInitialize(&pre);
    PyConfig cfg;
    PyConfig_InitIsolatedConfig(&cfg);
    cfg.write_bytecode = 0;
    cfg.install_signal_handlers = 0;
    cfg.use_system_logger = 1;
    if (!PyStatus_Exception(st)) {
        st = PyConfig_SetBytesString(&cfg, &cfg.home, [bundle stringByAppendingPathComponent:@"python"].fileSystemRepresentation);
    }
    if (!PyStatus_Exception(st)) st = Py_InitializeFromConfig(&cfg);
    PyConfig_Clear(&cfg);
    if (PyStatus_Exception(st)) {
        NSLog(@"yt-dlp: Python didn't start: %s", st.err_msg);
        return NO;
    }
    PyObject *path = PySys_GetObject("path");
    PyObject *dir = PyUnicode_FromString(lib.fileSystemRepresentation);
    if (path && dir) PyList_Insert(path, 0, dir);
    Py_XDECREF(dir);
    PyEval_SaveThread();
    return YES;
}

static void runJob(NSString *json) {
    PyGILState_STATE gil = PyGILState_Ensure();
    PyObject *mod = PyImport_ImportModule("holo_ytdlp");
    PyObject *r = mod ? PyObject_CallMethod(mod, "start", "s", json.UTF8String) : NULL;
    if (!r) PyErr_Print();
    Py_XDECREF(r);
    Py_XDECREF(mod);
    PyGILState_Release(gil);
}

void holo_ytdlp_job(const HoloYtHost *host, const char *bundle_dir, const char *work_dir, const char *job_json) {
    static dispatch_queue_t queue;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        gHost = *host;
        queue = dispatch_queue_create("holo.ytdlp", DISPATCH_QUEUE_SERIAL);
    });
    NSString *bundle = @(bundle_dir), *work = @(work_dir), *job = @(job_json);
    dispatch_async(queue, ^{
        static int started; // 0 = not yet, 1 = running, -1 = failed
        if (!started) started = startPython(bundle, work) ? 1 : -1;
        if (started > 0) runJob(job);
        else gHost.event("{\"type\":\"broken\"}");
    });
}
