/* The C half of Bridge.java: native methods that call back into Java,
 * throw, keep a global reference, and read arrays two ways. */
#include <jni.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static jobject kept_ref;

JNIEXPORT jint JNICALL JNI_OnLoad(JavaVM *vm, void *reserved) {
    JNIEnv *env;
    if ((*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_21) != JNI_OK)
        return JNI_ERR;
    printf("JNI_OnLoad: GetVersion says 0x%x\n", (*env)->GetVersion(env));
    fflush(stdout);
    return JNI_VERSION_21;
}

JNIEXPORT jint JNICALL Java_Bridge_add(JNIEnv *env, jclass c, jint a,
                                       jint b) {
    return a + b;
}

JNIEXPORT jdouble JNICALL Java_Bridge_mix(JNIEnv *env, jclass c, jint a,
    jlong b, jfloat cc, jdouble d, jint e, jint f, jint g, jint h, jdouble i,
    jfloat j, jdouble k, jdouble l, jdouble m, jdouble n, jdouble o,
    jdouble p, jint q) {
    return a + b + cc + d + e + f + g + h + i + j + k + l + m + n + o + p
        + q * 1000.0;
}

JNIEXPORT jstring JNICALL Java_Bridge_greet(JNIEnv *env, jobject self,
                                            jstring name) {
    const char *s = (*env)->GetStringUTFChars(env, name, NULL);
    char buf[256];
    snprintf(buf, sizeof buf, "hello, %s (%d chars, %d bytes)", s,
             (*env)->GetStringLength(env, name),
             (*env)->GetStringUTFLength(env, name));
    (*env)->ReleaseStringUTFChars(env, name, s);
    return (*env)->NewStringUTF(env, buf);
}

/* Splits on spaces: a String[] made in C. */
JNIEXPORT jobjectArray JNICALL Java_Bridge_split(JNIEnv *env, jclass c,
                                                 jstring str) {
    const char *s = (*env)->GetStringUTFChars(env, str, NULL);
    char *copy = strdup(s);
    (*env)->ReleaseStringUTFChars(env, str, s);
    jclass string = (*env)->FindClass(env, "java/lang/String");
    int n = 1;
    for (char *p = copy; *p; p++)
        n += *p == ' ';
    jobjectArray out = (*env)->NewObjectArray(env, n, string, NULL);
    int i = 0;
    for (char *w = strtok(copy, " "); w; w = strtok(NULL, " "))
        (*env)->SetObjectArrayElement(env, out, i++,
                                      (*env)->NewStringUTF(env, w));
    free(copy);
    return out;
}

/* Calls back into Java: an instance method with varargs, a static one
 * with a jvalue array, and one with a long, a float and a double. */
JNIEXPORT void JNICALL Java_Bridge_callback(JNIEnv *env, jobject self,
                                            jint n) {
    jclass cls = (*env)->GetObjectClass(env, self);
    jmethodID bump = (*env)->GetMethodID(env, cls, "bump", "(I)V");
    for (int i = 1; i <= n; i++)
        (*env)->CallVoidMethod(env, self, bump, i);
    jmethodID twice = (*env)->GetStaticMethodID(env, cls, "twice", "(JD)D");
    jvalue args[2];
    args[0].j = 20;
    args[1].d = 1.25;
    double t = (*env)->CallStaticDoubleMethodA(env, cls, twice, args);
    jmethodID mixed =
        (*env)->GetStaticMethodID(env, cls, "mixed", "(JFDI)D");
    double m = (*env)->CallStaticDoubleMethod(env, cls, mixed, (jlong)1,
                                              (jfloat)0.5f, 0.25, (jint)2);
    printf("callback: twice %.2f, mixed %.2f\n", t, m);
    fflush(stdout);
}

/* A Java method that throws, seen from C. */
JNIEXPORT jstring JNICALL Java_Bridge_callThrows(JNIEnv *env, jclass c) {
    jmethodID boom = (*env)->GetStaticMethodID(env, c, "boom", "()V");
    (*env)->CallStaticVoidMethod(env, c, boom);
    if (!(*env)->ExceptionCheck(env))
        return (*env)->NewStringUTF(env, "no exception");
    jthrowable e = (*env)->ExceptionOccurred(env);
    (*env)->ExceptionClear(env);
    jclass tc = (*env)->FindClass(env, "java/lang/Throwable");
    jmethodID msg =
        (*env)->GetMethodID(env, tc, "getMessage", "()Ljava/lang/String;");
    jstring m = (*env)->CallObjectMethod(env, e, msg);
    const char *s = (*env)->GetStringUTFChars(env, m, NULL);
    char buf[256];
    snprintf(buf, sizeof buf, "C caught: %s", s);
    (*env)->ReleaseStringUTFChars(env, m, s);
    return (*env)->NewStringUTF(env, buf);
}

JNIEXPORT void JNICALL Java_Bridge_fail(JNIEnv *env, jclass c,
                                        jstring msg) {
    const char *s = (*env)->GetStringUTFChars(env, msg, NULL);
    jclass ise = (*env)->FindClass(env, "java/lang/IllegalStateException");
    (*env)->ThrowNew(env, ise, s);
    (*env)->ReleaseStringUTFChars(env, msg, s);
}

JNIEXPORT void JNICALL Java_Bridge_keep(JNIEnv *env, jclass c, jobject o) {
    kept_ref = (*env)->NewGlobalRef(env, o);
}

JNIEXPORT jobject JNICALL Java_Bridge_kept(JNIEnv *env, jclass c) {
    return (*env)->NewLocalRef(env, kept_ref);
}

JNIEXPORT jint JNICALL Java_Bridge_sum(JNIEnv *env, jclass c,
                                       jintArray a) {
    jboolean copy;
    jint *p = (*env)->GetIntArrayElements(env, a, &copy);
    jint n = (*env)->GetArrayLength(env, a), s = 0;
    for (jint i = 0; i < n; i++)
        s += p[i];
    (*env)->ReleaseIntArrayElements(env, a, p, JNI_ABORT);
    printf("GetIntArrayElements: isCopy %d\n", copy);
    fflush(stdout);
    return s;
}

JNIEXPORT jint JNICALL Java_Bridge_sumCritical(JNIEnv *env, jclass c,
                                               jintArray a) {
    jboolean copy;
    jint n = (*env)->GetArrayLength(env, a), s = 0;
    jint *p = (*env)->GetPrimitiveArrayCritical(env, a, &copy);
    for (jint i = 0; i < n; i++)
        s += p[i];
    (*env)->ReleasePrimitiveArrayCritical(env, a, p, JNI_ABORT);
    printf("GetPrimitiveArrayCritical: isCopy %d\n", copy);
    fflush(stdout);
    return s;
}

JNIEXPORT void JNICALL Java_Bridge_fill(JNIEnv *env, jclass c, jintArray a,
                                        jint v) {
    jint *p = (*env)->GetIntArrayElements(env, a, NULL);
    jint n = (*env)->GetArrayLength(env, a);
    for (jint i = 0; i < n; i++)
        p[i] = v;
    (*env)->ReleaseIntArrayElements(env, a, p, 0);
}
