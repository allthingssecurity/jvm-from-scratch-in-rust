/* The C half of JniCost.java: an empty native, and three ways to read
 * an int[] from C. */
#include <jni.h>
#include <stdlib.h>

JNIEXPORT jint JNICALL Java_JniCost_nop(JNIEnv *env, jclass c, jint x) {
    return x;
}

static jlong sum(const jint *p, jint n) {
    jlong s = 0;
    for (jint i = 0; i < n; i++)
        s += p[i];
    return s;
}

/* A copy of the elements, freed without writing back. */
JNIEXPORT jlong JNICALL Java_JniCost_sumElements(JNIEnv *env, jclass c,
                                                 jintArray a) {
    jint n = (*env)->GetArrayLength(env, a);
    jint *p = (*env)->GetIntArrayElements(env, a, NULL);
    jlong s = sum(p, n);
    (*env)->ReleaseIntArrayElements(env, a, p, JNI_ABORT);
    return s;
}

/* The elements copied into a buffer of C's own. */
JNIEXPORT jlong JNICALL Java_JniCost_sumRegion(JNIEnv *env, jclass c,
                                               jintArray a) {
    jint n = (*env)->GetArrayLength(env, a);
    jint *p = malloc(sizeof(jint) * n);
    (*env)->GetIntArrayRegion(env, a, 0, n, p);
    jlong s = sum(p, n);
    free(p);
    return s;
}

/* The elements where they are, in the Java heap. */
JNIEXPORT jlong JNICALL Java_JniCost_sumCritical(JNIEnv *env, jclass c,
                                                 jintArray a) {
    jint n = (*env)->GetArrayLength(env, a);
    jint *p = (*env)->GetPrimitiveArrayCritical(env, a, NULL);
    jlong s = sum(p, n);
    (*env)->ReleasePrimitiveArrayCritical(env, a, p, JNI_ABORT);
    return s;
}
