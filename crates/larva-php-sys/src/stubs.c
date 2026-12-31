//! C bridge for LarvaPHP - wraps PHP SAPI embed functions from php8.dll.
//!
//! Links against php8.lib (import library for php8.dll).
//! All Zend types are opaque pointers - we don't include PHP headers.

#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <string.h>

// Opaque PHP types (match ffi.rs declarations)
typedef struct zval zval;
typedef struct zend_string zend_string;
typedef struct zend_array zend_array;
typedef struct zend_object zend_object;
typedef struct zend_class_entry zend_class_entry;
typedef struct zend_module_entry zend_module_entry;
typedef struct sapi_module_struct sapi_module_struct;

// ---- PHP SAPI embed functions (from php8.lib / php8.dll) ----

// These are declared extern and resolved at link time against php8.lib
extern int php_module_startup(void *sapi_module, void *additional_modules, int num_additional_modules);
extern int php_module_shutdown(void);
extern void php_request_startup(void);
extern void php_request_shutdown(void);
extern int php_execute_script(void *file_handle);
extern void php_register_variable_safe(const char *key, const char *val, size_t val_len, zval *track_vars_array);
extern void php_register_variable(const char *key, const char *val, size_t val_len, zval *track_vars_array);
extern void *php_output_get_contents(void);
extern void php_output_activate(void);
extern void php_output_end_all(void);
extern int zend_stream_init_filename(void *handle, const char *filename);
extern int zend_stream_open(void *handle);
extern void zend_destroy_file_handle(void *handle);

// ---- Output capture helper ----

/// Execute a PHP script and capture its output.
/// Returns a malloc'd null-terminated string (caller must free), or NULL on error.
char *larva_php_execute_and_capture(const char *script_path) {
    php_output_activate();
    
    // Open and execute the script file
    void *file_handle = malloc(sizeof(void *) * 4); // rough size for zend_file_handle
    if (!file_handle) return NULL;
    memset(file_handle, 0, sizeof(void *) * 4);
    
    if (zend_stream_init_filename(file_handle, script_path) != 0) {
        free(file_handle);
        return NULL;
    }
    
    php_execute_script(file_handle);
    zend_destroy_file_handle(file_handle);
    free(file_handle);
    
    // Get output buffer contents
    void *output = php_output_get_contents();
    php_output_end_all();
    
    if (!output) return NULL;
    
    // Convert zend_string to C string (zend_string has len + val[1])
    // Layout: [zend_refcounted_h gc][ulong h][size_t len][char val[1]]
    // We skip the header to get to len and val
    unsigned char *p = (unsigned char *)output;
    // Skip gc (8 bytes: refcount 4 + u 4)
    p += 8;
    // Skip h (8 bytes)
    p += 8;
    // Read len (8 bytes on 64-bit)
    size_t len = *(size_t *)p;
    p += 8;
    // val starts here
    char *val = (char *)p;
    
    // Allocate and copy
    char *result = malloc(len + 1);
    if (!result) return NULL;
    memcpy(result, val, len);
    result[len] = '\0';
    
    return result;
}

// ---- Version and config ----

typedef struct {
    unsigned char major_version;
    unsigned char minor_version;
    unsigned char release_version;
    const char *extra_version;
    const char *version;
    unsigned long version_id;
} frankenphp_version_t;

typedef struct {
    int zts;
    int zend_signals;
    int zend_max_execution_timers;
} frankenphp_config_t;

frankenphp_version_t frankenphp_get_version(void) {
    frankenphp_version_t v = {8, 3, 33, "", "8.3.33", 80333};
    return v;
}

frankenphp_config_t frankenphp_get_config(void) {
    frankenphp_config_t c = {0, 0, 0};
    return c;
}

// ---- Thread management ----

static int g_main_thread_started = 0;
static unsigned long g_thread_index = 0;

int frankenphp_new_main_thread(int num_threads) {
    (void)num_threads;
    if (g_main_thread_started) return 0;
    // PHP module startup will be called from Rust side via ffi
    g_main_thread_started = 1;
    return 0;
}

int frankenphp_new_php_thread(unsigned long thread_index) {
    g_thread_index = thread_index;
    return 1;
}

void frankenphp_init_thread_metrics(int max_threads) {
    (void)max_threads;
}

void frankenphp_destroy_thread_metrics(void) {
}

unsigned long frankenphp_get_thread_memory_usage(unsigned long thread_index) {
    (void)thread_index;
    return 0;
}

unsigned long frankenphp_thread_index(void) {
    return g_thread_index;
}

// ---- Context management ----

void frankenphp_update_local_thread_context(int is_worker) {
    (void)is_worker;
}

int frankenphp_shutdown_dummy_request(void) {
    php_request_shutdown();
    return 1;
}

int frankenphp_execute_script_cli(char *script, int argc, char **argv, int eval) {
    (void)script;
    (void)argc;
    (void)argv;
    (void)eval;
    // TODO: implement CLI script execution via php_execute_script
    return 0;
}

// ---- Environment variables ----

void frankenphp_register_known_variable(void *z_key, char *value, unsigned long val_len, void *track_vars_array) {
    (void)z_key;
    (void)value;
    (void)val_len;
    (void)track_vars_array;
}

void frankenphp_register_variable_safe(char *key, char *val, unsigned long val_len, void *track_vars_array) {
    php_register_variable_safe(key, val, val_len, (zval *)track_vars_array);
}

void frankenphp_register_server_vars(void *track_vars_array, void *vars) {
    (void)track_vars_array;
    (void)vars;
}

void frankenphp_add_to_prepared_env(char *name, unsigned long name_len, char *val, unsigned long val_len, unsigned long size) {
    (void)name;
    (void)name_len;
    (void)val;
    (void)val_len;
    (void)size;
}

void *frankenphp_init_persistent_string(const char *string, unsigned long len) {
    (void)string;
    (void)len;
    return NULL;
}

int frankenphp_get_current_memory_limit(void) {
    return -1;
}

// ---- Force kill ----

typedef int force_kill_slot;

void frankenphp_force_kill_thread(force_kill_slot slot) {
    (void)slot;
}

void frankenphp_release_thread_for_kill(force_kill_slot slot) {
    (void)slot;
}

// ---- Extension registration ----

void register_extensions(zend_module_entry **m, int len) {
    (void)m;
    (void)len;
}

// ---- Interned strings ----

typedef struct {
    void *strings;
} frankenphp_interned_strings_t;

frankenphp_interned_strings_t frankenphp_strings = {0};

// ---- Zend hash string update ----

zval *__hash_update_string__(zend_array *ht, zend_string *k, zend_string *v) {
    (void)ht;
    (void)k;
    (void)v;
    return NULL;
}

void larva_php_free_string(char *s) {
    free(s);
}

// ============================================================================
// Zend Engine helpers referenced by larva_php::types (mirror of types.c).
//
// php8.dll does NOT export these: in PHP 8 they are static inline functions
// in the Zend headers, and the Windows PHP binaries ship no headers, so the
// release link of `types.rs` needs local definitions.  They are implemented
// against the PHP 8.3 x64 ABI, verified against php-src branch PHP-8.3
// (zend_types.h, zend_hash.h, zend_hash.c, zend_string.h, zend_API.h).
//
//   zval        : value(8) + type_info(4) + u2(4)                  = 16
//   zend_string : gc(8) + h(8) + len(8) + val[]                = 24 + len
//   Bucket      : zval(16) + h(8) + key(8)                        = 32
//   HashTable   : gc(8) + flags(4) + nTableMask(4) + arData(8)
//                 + nNumUsed(4) + nNumOfElements(4) + nTableSize(4)
//                 + nInternalPointer(4) + nNextFreeElement(8)
//                 + pDestructor(8)                                = 56
// ============================================================================

#include <stdint.h>
#include <stdbool.h>

// ---- PHP 8.3 constants (zend_types.h / zend_hash.h) ----

#define LARVA_IS_UNDEF   0
#define LARVA_IS_NULL    1
#define LARVA_IS_FALSE   2
#define LARVA_IS_TRUE    3
#define LARVA_IS_LONG    4
#define LARVA_IS_DOUBLE  5
#define LARVA_IS_STRING  6
#define LARVA_IS_ARRAY   7

#define LARVA_Z_TYPE_FLAGS_SHIFT 8
#define LARVA_IS_TYPE_REFCOUNTED  (1u << 0)
#define LARVA_IS_TYPE_COLLECTABLE (1u << 1)
#define LARVA_IS_STRING_EX \
    (LARVA_IS_STRING | (LARVA_IS_TYPE_REFCOUNTED << LARVA_Z_TYPE_FLAGS_SHIFT))
#define LARVA_IS_ARRAY_EX \
    (LARVA_IS_ARRAY | ((LARVA_IS_TYPE_REFCOUNTED | LARVA_IS_TYPE_COLLECTABLE) \
                       << LARVA_Z_TYPE_FLAGS_SHIFT))

// GC flags live in bits 4..9 of zend_refcounted_h.u (GC_FLAGS_MASK 0x3f0).
#define LARVA_GC_PROTECTED  (1u << 5) /* PHP: "used for recursion detection" */
#define LARVA_GC_IMMUTABLE  (1u << 6) /* == IS_STR_INTERNED for strings      */
#define LARVA_GC_PERSISTENT (1u << 7) /* == IS_STR_PERSISTENT for strings    */

// HashTable flags (zend_hash.h)
#define LARVA_HASH_FLAG_UNINITIALIZED (1u << 3)
#define LARVA_HT_MIN_SIZE 8u
#define LARVA_HT_MIN_MASK ((uint32_t)-2) /* HT_MIN_MASK */

// ---- ABI layouts (PHP 8.3 x64) ----

typedef union larva_zval_value {
    int64_t l;
    double d;
    void *ptr;
    uint64_t u64;
} larva_zval_value;

typedef struct larva_zval {
    larva_zval_value value; /* 0  */
    uint32_t type_info;     /* 8  */
    uint32_t u2;            /* 12 */
} larva_zval;               /* 16 */

typedef struct larva_zend_string {
    uint32_t refcount;      /* 0: GC refcount                          */
    uint32_t type_info;     /* 4: GC type (bits 0..3) + flags (4..9)   */
    uint64_t h;             /* 8: hash value                           */
    size_t len;             /* 16                                      */
    char val[1];            /* 24: payload (flexible)                  */
} larva_zend_string;

typedef struct larva_bucket {
    larva_zval val;         /* 0  */
    uint64_t h;             /* 16 */
    larva_zend_string *key; /* 24 */
} larva_bucket;             /* 32 */

typedef struct larva_ht {
    uint32_t refcount;          /* 0  */
    uint32_t type_info;         /* 4  */
    uint32_t flags;             /* 8  */
    uint32_t nTableMask;        /* 12 */
    larva_bucket *arData;       /* 16 */
    uint32_t nNumUsed;          /* 24 */
    uint32_t nNumOfElements;    /* 28 */
    uint32_t nTableSize;        /* 32 */
    uint32_t nInternalPointer;  /* 36 */
    int64_t nNextFreeElement;   /* 40 */
    void (*pDestructor)(void *);/* 48 */
} larva_ht;                     /* 56 */

// Compile-time guards against layout drift.
typedef char larva_check_zval_size[(sizeof(larva_zval) == 16) ? 1 : -1];
typedef char larva_check_bucket_size[(sizeof(larva_bucket) == 32) ? 1 : -1];
typedef char larva_check_ht_size[(sizeof(larva_ht) == 56) ? 1 : -1];
typedef char larva_check_str_val_off[
    (offsetof(larva_zend_string, val) == 24) ? 1 : -1];
typedef char larva_check_ardata_off[(offsetof(larva_ht, arData) == 16) ? 1 : -1];

// ---- Imports from php8.dll ----
//
// Some Zend functions are exported under stdcall-style decorated names
// (e.g. `_emalloc@@8`; verified with dumpbin /linkermember on php8.lib).
// /alternatename maps our plain local names onto those exports.  The others
// are exported undecorated and can be declared directly.

extern void *larva_raw_emalloc(size_t size);
extern void larva_raw_efree(void *ptr);

#pragma comment(linker, "/alternatename:larva_raw_emalloc=_emalloc@@8")
#pragma comment(linker, "/alternatename:larva_raw_efree=_efree@@8")

extern void zval_ptr_dtor(zval *zv); /* exported undecorated */
// Real signatures (zend_API.h).  zend_is_callable returns C bool (AL only),
// so it is declared as unsigned char and masked to be ABI-safe.
extern unsigned char zend_is_callable(zval *callable, unsigned int check_flags,
                                      void **callable_name);
extern int _call_user_function_impl(void *object, void *function_name,
                                    void *retval_ptr, unsigned int param_count,
                                    void *params, void *named_params);

// ---- zval construction (mirror PHP ZVAL_* macros) ----

void __zval_null__(zval *zv) {
    larva_zval *z = (larva_zval *)zv;
    z->type_info = LARVA_IS_NULL; /* ZVAL_NULL only sets the type */
}

void __zval_bool__(zval *zv, bool val) {
    larva_zval *z = (larva_zval *)zv;
    z->type_info = val ? LARVA_IS_TRUE : LARVA_IS_FALSE; /* ZVAL_BOOL */
}

void __zval_long__(zval *zv, int64_t val) {
    larva_zval *z = (larva_zval *)zv;
    z->value.l = val;
    z->type_info = LARVA_IS_LONG; /* ZVAL_LONG */
}

void __zval_double__(zval *zv, double val) {
    larva_zval *z = (larva_zval *)zv;
    z->value.d = val;
    z->type_info = LARVA_IS_DOUBLE; /* ZVAL_DOUBLE */
}

void __zval_string__(zval *zv, zend_string *str) {
    larva_zval *z = (larva_zval *)zv;
    z->value.ptr = str;
    z->type_info = LARVA_IS_STRING_EX; /* ZVAL_NEW_STR */
}

void __zval_arr__(zval *zv, zend_array *arr) {
    larva_zval *z = (larva_zval *)zv;
    z->value.ptr = arr;
    z->type_info = LARVA_IS_ARRAY_EX; /* ZVAL_ARR */
}

// ---- zend_string (mirror zend_string_alloc/init/release) ----

static larva_zend_string *larva_zend_string_alloc(size_t len, bool persistent) {
    larva_zend_string *s;
    size_t total;

    if (len > SIZE_MAX - 32) return NULL; /* overflow guard */
    total = offsetof(larva_zend_string, val) + len + 1;

    /* PHP: pemalloc(total, persistent) -> malloc / emalloc */
    s = (larva_zend_string *)(persistent ? malloc(total)
                                         : larva_raw_emalloc(total));
    if (!s) return NULL;

    s->refcount = 1;
    /* GC_TYPE_INFO = GC_STRING | (IS_STR_PERSISTENT << GC_FLAGS_SHIFT) */
    s->type_info = (uint32_t)LARVA_IS_STRING |
                   (persistent ? LARVA_GC_PERSISTENT : 0u);
    s->h = 0;
    s->len = len;
    s->val[0] = '\0';
    return s;
}

zend_string *zend_string_init(const char *str, size_t len, bool persistent) {
    larva_zend_string *s = larva_zend_string_alloc(len, persistent);
    if (!s) return NULL;
    if (len && str) memcpy(s->val, str, len);
    s->val[len] = '\0';
    return (zend_string *)s;
}

void zend_string_release(zend_string *zs) {
    larva_zend_string *s = (larva_zend_string *)zs;
    if (!s) return;
    /* Mirror: if (!ZSTR_IS_INTERNED(s)) { if (GC_DELREF(s) == 0) pefree(...) } */
    if (s->type_info & LARVA_GC_IMMUTABLE) return; /* interned */
    if (s->refcount == 0) return;
    if (--s->refcount > 0) return;
    if (s->type_info & LARVA_GC_PERSISTENT) {
        free(s); /* pefree(s, persistent) -> free() */
    } else {
        larva_raw_efree(s); /* pefree(s, 0) -> efree() */
    }
}

void __zval_empty_string__(zval *zv) {
    __zval_string__(zv, (zend_string *)larva_zend_string_alloc(0, 0));
}

// ---- HashTable creation (mirror _zend_hash_finit_int) ----

/* Uninitialized HashTables point arData 8 bytes past this sentinel
 * (PHP: HT_SET_DATA_ADDR(ht, &uninitialized_bucket) with nTableMask =
 * HT_MIN_MASK = -2, i.e. HT_HASH_SIZE = 2 * sizeof(uint32_t) = 8). */
static const uint32_t larva_uninitialized_bucket[2] = {0, 0};

zend_array *__zend_new_array__(uint32_t size) {
    larva_ht *ht;
    uint32_t n = size;

    ht = (larva_ht *)larva_raw_emalloc(sizeof(larva_ht));
    if (!ht) return NULL;

    /* zend_hash_check_size: power of two, minimum HT_MIN_SIZE */
    if (n <= LARVA_HT_MIN_SIZE) {
        n = LARVA_HT_MIN_SIZE;
    } else {
        n--;
        n |= n >> 1; n |= n >> 2; n |= n >> 4; n |= n >> 8; n |= n >> 16;
        n++;
    }

    ht->refcount = 1;
    ht->type_info = (uint32_t)LARVA_IS_ARRAY; /* GC_ARRAY, non-persistent */
    ht->flags = LARVA_HASH_FLAG_UNINITIALIZED;
    ht->nTableMask = LARVA_HT_MIN_MASK;
    ht->arData = (larva_bucket *)((const char *)larva_uninitialized_bucket + 8);
    ht->nNumUsed = 0;
    ht->nNumOfElements = 0;
    ht->nInternalPointer = 0;
    ht->nNextFreeElement = INT64_MIN; /* ZEND_LONG_MIN */
    ht->pDestructor = (void (*)(void *))zval_ptr_dtor;
    ht->nTableSize = n;
    return (zend_array *)ht;
}

// ---- Memory management ----

void *__emalloc__(size_t size) {
    return larva_raw_emalloc(size);
}

void __efree__(void *ptr) {
    if (ptr) larva_raw_efree(ptr);
}

// ---- zval type inspection ----

uint8_t zval_get_type(const zval *zv) {
    return (uint8_t)(((const larva_zval *)zv)->type_info & 0xffu);
}

// ---- Array recursion protection (GC_PROTECTED) ----

bool __zend_array_is_recursive__(zend_array *arr) {
    larva_ht *ht = (larva_ht *)arr;
    return ht != NULL && (ht->type_info & LARVA_GC_PROTECTED) != 0;
}

void __zend_array_protect_recursion__(zend_array *arr) {
    larva_ht *ht = (larva_ht *)arr;
    if (ht) ht->type_info |= LARVA_GC_PROTECTED;
}

void __zend_array_unprotect_recursion__(zend_array *arr) {
    larva_ht *ht = (larva_ht *)arr;
    if (ht) ht->type_info &= ~(uint32_t)LARVA_GC_PROTECTED;
}

// ---- Hash table data access ----
//
// Packed arrays store a zval[] at arData; mixed arrays store Bucket[].
// Both are indexed up to nNumUsed (PHP 8.3 zend_hash.h layout).

zval *get_ht_packed_data(zend_array *arr, uint32_t index) {
    larva_ht *ht = (larva_ht *)arr;
    if (!ht || index >= ht->nNumUsed) return NULL;
    return (zval *)&((larva_zval *)ht->arData)[index];
}

larva_bucket *get_ht_bucket_data(zend_array *arr, uint32_t index) {
    larva_ht *ht = (larva_ht *)arr;
    if (!ht || index >= ht->nNumUsed) return NULL;
    return &ht->arData[index];
}

// ---- Callable invocation (mirror types.c wrappers) ----

int __zend_is_callable__(zval *cb) {
    if (!cb) return 0;
    return (int)(zend_is_callable(cb, 0, NULL) & 1u);
}

int __call_user_function__(zval *function_name, zval *retval,
                           uint32_t param_count, zval *params) {
    /* PHP 8.3: _call_user_function_impl(object, function_name, retval,
     *           param_count, params, named_params) -> zend_result (0 = OK) */
    return _call_user_function_impl(NULL, function_name, retval, param_count,
                                    params, NULL);
}
