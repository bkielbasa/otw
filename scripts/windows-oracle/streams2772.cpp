// What Windows.Storage.Streams' DataWriter, InMemoryRandomAccessStream and
// RandomAccessStreamReference answer a desktop program (#2772): their
// factories, interfaces and names, a writer with and without a stream, its
// buffer, the asynchronous store, the stream itself and a reference to it.
//
//   streams2772.exe PART MODE      (PART: classes, writer, store, stream,
//                                   reference; MODE: sta, mta)
//
// A line is "what = what came of it"; pointers are only "some", "null" or
// "unwritten". (Not asked: a NULL out of ActivateInstance, DetachBuffer and
// CreateFromStream and WriteBytes of one byte at NULL, which are access
// violations.)
//
//   cl /EHsc streams2772.cpp ole32.lib oleaut32.lib runtimeobject.lib
#include <windows.h>
#include <objidl.h>
#include <roapi.h>
#include <winstring.h>
#include <activation.h>
#include <weakreference.h>
#include <robuffer.h>
#include <windows.foundation.h>
#include <windows.storage.streams.h>
#include <wrl.h>
#include <stdio.h>
#include <string.h>
#include <string>

using namespace Microsoft::WRL;
using namespace ABI::Windows::Foundation;
using namespace ABI::Windows::Storage::Streams;

static const wchar_t WRITER[] = L"Windows.Storage.Streams.DataWriter";
static const wchar_t MEMORY[] = L"Windows.Storage.Streams.InMemoryRandomAccessStream";
static const wchar_t REFERENCE[] = L"Windows.Storage.Streams.RandomAccessStreamReference";

#define NOWHERE ((void *)0x77)
static const char *pointer(void *p) { return p == NOWHERE ? "unwritten" : p ? "some" : "null"; }
static std::string narrow(HSTRING s)
{
    std::string out;
    UINT32 n = 0;
    const wchar_t *text = WindowsGetStringRawBuffer(s, &n);
    for (UINT32 i = 0; i < n; i++)
        out += text[i] < 0x7F ? (char)text[i] : '?';
    return "'" + out + "'";
}
static std::string iid_text(REFIID iid)
{
    wchar_t text[40];
    char out[40];
    StringFromGUID2(iid, text, 40);
    for (int i = 0; i < 40; i++)
        out[i] = (char)text[i];
    return out;
}
static HRESULT factory(const wchar_t *name, REFIID iid, void **out)
{
    HSTRING h = 0;
    WindowsCreateString(name, (UINT32)wcslen(name), &h);
    HRESULT hr = RoGetActivationFactory(h, iid, out);
    WindowsDeleteString(h);
    return hr;
}
template <class T> static ComPtr<T> activate(const wchar_t *name)
{
    HSTRING h = 0;
    ComPtr<IInspectable> made;
    ComPtr<T> out;
    WindowsCreateString(name, (UINT32)wcslen(name), &h);
    HRESULT hr = RoActivateInstance(h, &made);
    WindowsDeleteString(h);
    if (FAILED(hr))
        printf("RoActivateInstance = %08lx\n", hr);
    else
        made.As(&out);
    return out;
}

/* The interfaces, name, trust and IIDs of an object. */
static void about(const char *what, IUnknown *object)
{
    static const struct { const char *name; IID iid; } IIDS[] = {
        {"IUnknown", __uuidof(IUnknown)}, {"IInspectable", __uuidof(IInspectable)}, {"IActivationFactory", __uuidof(IActivationFactory)},
        {"IAgileObject", __uuidof(IAgileObject)}, {"IMarshal", __uuidof(IMarshal)}, {"IWeakReferenceSource", __uuidof(IWeakReferenceSource)},
        {"IClosable", __uuidof(IClosable)}, {"IAsyncInfo", __uuidof(IAsyncInfo)}, {"IBuffer", __uuidof(IBuffer)},
        {"IBufferByteAccess", __uuidof(Windows::Storage::Streams::IBufferByteAccess)}, {"IDataWriter", __uuidof(IDataWriter)},
        {"IDataWriterFactory", __uuidof(IDataWriterFactory)}, {"IRandomAccessStream", __uuidof(IRandomAccessStream)},
        {"IInputStream", __uuidof(IInputStream)}, {"IOutputStream", __uuidof(IOutputStream)}, {"IContentTypeProvider", __uuidof(IContentTypeProvider)},
        {"IRandomAccessStreamReference", __uuidof(IRandomAccessStreamReference)},
        {"IRandomAccessStreamReferenceStatics", __uuidof(IRandomAccessStreamReferenceStatics)},
    };
    if (!object || object == NOWHERE) {
        printf("%s none\n", what);
        return;
    }
    ComPtr<IUnknown> self;
    object->QueryInterface(IID_PPV_ARGS(&self));
    printf("%s has", what);
    for (auto &entry : IIDS) {
        IUnknown *got = (IUnknown *)NOWHERE;
        if (SUCCEEDED(object->QueryInterface(entry.iid, (void **)&got)) && got) {
            ComPtr<IUnknown> same;
            got->QueryInterface(IID_PPV_ARGS(&same));
            printf(" %s%s", entry.name, same == self ? "" : "(another)");
            got->Release();
        }
    }
    printf("\n");
    ComPtr<IInspectable> inspectable;
    if (FAILED(object->QueryInterface(IID_PPV_ARGS(&inspectable))))
        return;
    HSTRING name = 0;
    TrustLevel trust = (TrustLevel)0x77;
    ULONG count = 0x77;
    IID *iids = 0;
    HRESULT hr = inspectable->GetRuntimeClassName(&name);
    printf("%s name = %08lx %s\n", what, hr, name ? narrow(name).c_str() : "null");
    hr = inspectable->GetTrustLevel(&trust);
    printf("%s trust = %08lx %x\n", what, hr, (unsigned)trust);
    hr = inspectable->GetIids(&count, &iids);
    printf("%s iids = %08lx %lu", what, hr, count);
    for (ULONG i = 0; SUCCEEDED(hr) && iids && i < count; i++)
        printf(" %s", iid_text(iids[i]).c_str());
    printf("\n");
    CoTaskMemFree(iids);
}

static void classes()
{
    static const struct { const wchar_t *name; const char *what; IID iid; } CLASSES[] = {
        {WRITER, "DataWriter", __uuidof(IDataWriterFactory)},
        {MEMORY, "InMemoryRandomAccessStream", IID_NULL},
        {REFERENCE, "RandomAccessStreamReference", __uuidof(IRandomAccessStreamReferenceStatics)},
    };
    for (auto &c : CLASSES) {
        printf("# %s\n", c.what);
        IUnknown *generic = (IUnknown *)NOWHERE, *statics = (IUnknown *)NOWHERE, *again = 0;
        printf("factory = %08lx", factory(c.name, __uuidof(IActivationFactory), (void **)&generic));
        printf(" %s\n", pointer(generic));
        factory(c.name, __uuidof(IActivationFactory), (void **)&again);
        printf("factory again %s\n", again == generic ? "same" : "another");
        about("factory", generic);
        if (c.iid != IID_NULL) {
            printf("statics = %08lx", factory(c.name, c.iid, (void **)&statics));
            printf(" %s\n", pointer(statics));
            about("statics", statics);
        }
        IInspectable *instance = (IInspectable *)NOWHERE;
        HRESULT hr = generic && generic != NOWHERE ? ((IActivationFactory *)generic)->ActivateInstance(&instance) : E_FAIL;
        printf("ActivateInstance = %08lx %s\n", hr, pointer(instance));
        if (SUCCEEDED(hr))
            about("instance", instance);
    }
}

static void unstored(IDataWriter *writer, const char *after)
{
    UINT32 n = 0x77;
    HRESULT hr = writer->get_UnstoredBufferLength(&n);
    printf("unstored after %s = %08lx %x\n", after, hr, n);
}
static void bytes_of(const char *what, IBuffer *buffer)
{
    if (!buffer || buffer == NOWHERE) {
        printf("%s bytes none\n", what);
        return;
    }
    UINT32 length = 0x77, capacity = 0x77;
    buffer->get_Length(&length);
    buffer->get_Capacity(&capacity);
    ComPtr<Windows::Storage::Streams::IBufferByteAccess> access;
    BYTE *data = 0;
    buffer->QueryInterface(IID_PPV_ARGS(&access));
    if (access)
        access->Buffer(&data);
    printf("%s length %x capacity %s bytes ", what, length, capacity == length ? "same" : capacity > length ? "more" : "less");
    for (UINT32 i = 0; data && i < length && i < 80; i++)
        printf("%02x", data[i]);
    printf("\n");
}

/* A Completed handler that says what it was given and sets an event. */
template <class Handler, class Operation> struct Waiter : RuntimeClass<RuntimeClassFlags<ClassicCom>, Handler, FtmBase> {
    HANDLE done = CreateEventW(0, TRUE, FALSE, 0);
    DWORD thread = GetCurrentThreadId();
    int status = 0x77;
    bool other = false;
    IUnknown *given = 0;
    STDMETHODIMP Invoke(Operation *operation, AsyncStatus s) override
    {
        status = (int)s;
        given = operation;
        other = GetCurrentThreadId() != thread;
        SetEvent(done);
        return S_OK;
    }
};
template <class Handler, class Operation> static void finish(const char *what, Operation *operation)
{
    ComPtr<IAsyncInfo> info;
    operation->QueryInterface(IID_PPV_ARGS(&info));
    HRESULT error = 0x77;
    unsigned id = 0;
    info->get_Id(&id);
    printf("%s id %s\n", what, id ? "some" : "0");
    Handler *none = (Handler *)NOWHERE;
    HRESULT hr = operation->get_Completed(&none);
    printf("%s get_Completed = %08lx %s\n", what, hr, pointer(none));
    ComPtr<Waiter<Handler, Operation>> waiter = Make<Waiter<Handler, Operation>>();
    hr = operation->put_Completed(waiter.Get());
    DWORD waited = hr == S_OK ? WaitForSingleObject(waiter->done, 10000) : 0x77;
    printf("%s put_Completed = %08lx waited %lx status %x same %d\n", what, hr, waited, waiter->status, waiter->given == operation);
    printf("%s put_Completed again = %08lx\n", what, operation->put_Completed(waiter.Get()));
    AsyncStatus status = (AsyncStatus)0x77;
    hr = info->get_Status(&status);
    printf("%s status = %08lx %x", what, hr, (unsigned)status);
    hr = info->get_ErrorCode(&error);
    printf(" error = %08lx %08lx\n", hr, error);
}
typedef IAsyncOperation<UINT32> StoreOperation;
typedef IAsyncOperationCompletedHandler<UINT32> StoreHandler;
typedef IAsyncOperation<bool> FlushOperation;
typedef IAsyncOperationCompletedHandler<bool> FlushHandler;

static void store(const char *what, IDataWriter *writer)
{
    StoreOperation *operation = (StoreOperation *)NOWHERE;
    HRESULT hr = writer->StoreAsync(&operation);
    printf("%s StoreAsync = %08lx %s\n", what, hr, pointer(operation));
    unstored(writer, "StoreAsync");
    if (FAILED(hr) || !operation || operation == NOWHERE)
        return;
    about(what, operation);
    finish<StoreHandler>(what, operation);
    for (int i = 0; i < 2; i++) {
        UINT32 n = 0x77;
        hr = operation->GetResults(&n);
        printf("%s GetResults = %08lx %x\n", what, hr, n);
    }
    ComPtr<IAsyncInfo> info;
    operation->QueryInterface(IID_PPV_ARGS(&info));
    printf("%s Close = %08lx\n", what, info->Close());
    UINT32 n = 0x77;
    hr = operation->GetResults(&n);
    printf("%s GetResults closed = %08lx %x\n", what, hr, n);
}
static void flush(const char *what, IDataWriter *writer)
{
    FlushOperation *operation = (FlushOperation *)NOWHERE;
    HRESULT hr = writer->FlushAsync(&operation);
    printf("%s FlushAsync = %08lx %s\n", what, hr, pointer(operation));
    if (FAILED(hr) || !operation || operation == NOWHERE)
        return;
    about(what, operation);
    finish<FlushHandler>(what, operation);
    boolean b = 0x77;
    hr = operation->GetResults(&b);
    printf("%s GetResults = %08lx %x\n", what, hr, b);
}

static void fill(IDataWriter *writer)
{
    BYTE data[] = {1, 2, 3, 4, 5};
    HSTRING text = 0;
    static const wchar_t TEXT[] = L"a\u00e9\u20ac";
    WindowsCreateString(TEXT, 3, &text);
    GUID guid = {0x01234567, 0x89ab, 0xcdef, {1, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef}};
    printf("WriteByte = %08lx\n", writer->WriteByte(0xFE));
    printf("WriteBytes 5 = %08lx\n", writer->WriteBytes(5, data));
    printf("WriteBytes 0 = %08lx\n", writer->WriteBytes(0, data));
    printf("WriteBytes 0 null = %08lx\n", writer->WriteBytes(0, 0));
    printf("WriteBoolean = %08lx\n", writer->WriteBoolean(1));
    printf("WriteInt16 = %08lx\n", writer->WriteInt16(0x0102));
    printf("WriteUInt16 = %08lx\n", writer->WriteUInt16(0x0304));
    printf("WriteInt32 = %08lx\n", writer->WriteInt32(0x01020304));
    printf("WriteUInt32 = %08lx\n", writer->WriteUInt32(0x05060708));
    printf("WriteInt64 = %08lx\n", writer->WriteInt64(0x0102030405060708));
    printf("WriteUInt64 = %08lx\n", writer->WriteUInt64(0x1112131415161718));
    printf("WriteSingle = %08lx\n", writer->WriteSingle(1.5f));
    printf("WriteDouble = %08lx\n", writer->WriteDouble(1.5));
    printf("WriteGuid = %08lx\n", writer->WriteGuid(guid));
    UINT32 n = 0x77;
    HRESULT hr = writer->MeasureString(text, &n);
    printf("MeasureString = %08lx %x\n", hr, n);
    n = 0x77;
    hr = writer->WriteString(text, &n);
    printf("WriteString = %08lx %x\n", hr, n);
    n = 0x77;
    hr = writer->WriteString(0, &n);
    printf("WriteString empty = %08lx %x\n", hr, n);
    unstored(writer, "the writes");
}

static void writer_part()
{
    ComPtr<IDataWriter> writer = activate<IDataWriter>(WRITER);
    if (!writer)
        return;
    UnicodeEncoding encoding = (UnicodeEncoding)0x77;
    ByteOrder order = (ByteOrder)0x77;
    HRESULT hr = writer->get_UnicodeEncoding(&encoding);
    printf("get_UnicodeEncoding = %08lx %x\n", hr, (unsigned)encoding);
    hr = writer->get_ByteOrder(&order);
    printf("get_ByteOrder = %08lx %x\n", hr, (unsigned)order);
    unstored(writer.Get(), "nothing");
    IBuffer *buffer = (IBuffer *)NOWHERE;
    hr = writer->DetachBuffer(&buffer);
    printf("DetachBuffer of nothing = %08lx %s\n", hr, pointer(buffer));
    bytes_of("nothing", buffer);
    fill(writer.Get());
    buffer = (IBuffer *)NOWHERE;
    hr = writer->DetachBuffer(&buffer);
    printf("DetachBuffer = %08lx %s\n", hr, pointer(buffer));
    unstored(writer.Get(), "DetachBuffer");
    bytes_of("all", buffer);
    about("buffer", buffer);
    if (buffer && buffer != NOWHERE) {
        UINT32 capacity = 0;
        buffer->get_Capacity(&capacity);
        printf("put_Length 3 = %08lx\n", buffer->put_Length(3));
        printf("put_Length over = %08lx\n", buffer->put_Length(capacity + 1));
        bytes_of("cut", buffer);
        printf("WriteBuffer = %08lx\n", writer->WriteBuffer(buffer));
        printf("WriteBuffer null = %08lx\n", writer->WriteBuffer(0));
        printf("WriteBufferRange 1 2 = %08lx\n", writer->WriteBufferRange(buffer, 1, 2));
        printf("WriteBufferRange 2 2 = %08lx\n", writer->WriteBufferRange(buffer, 2, 2));
        printf("WriteBufferRange 3 0 = %08lx\n", writer->WriteBufferRange(buffer, 3, 0));
        unstored(writer.Get(), "WriteBuffer");
    }
    printf("put_ByteOrder 1 = %08lx\n", writer->put_ByteOrder(ByteOrder_LittleEndian));
    printf("put_ByteOrder 2 = %08lx\n", writer->put_ByteOrder((ByteOrder)2));
    printf("put_UnicodeEncoding 1 = %08lx\n", writer->put_UnicodeEncoding(UnicodeEncoding_Utf16LE));
    printf("put_UnicodeEncoding 3 = %08lx\n", writer->put_UnicodeEncoding((UnicodeEncoding)3));
    printf("# little endian, UTF-16LE\n");
    fill(writer.Get());
    buffer = (IBuffer *)NOWHERE;
    writer->DetachBuffer(&buffer);
    bytes_of("all", buffer);
    writer->put_UnicodeEncoding(UnicodeEncoding_Utf16BE);
    printf("# UTF-16BE\n");
    fill(writer.Get());
    buffer = (IBuffer *)NOWHERE;
    writer->DetachBuffer(&buffer);
    bytes_of("all", buffer);
    printf("# no stream\n");
    writer->WriteByte(1);
    store("streamless", writer.Get());
    flush("streamless", writer.Get());
    IOutputStream *stream = (IOutputStream *)NOWHERE;
    hr = writer->DetachStream(&stream);
    printf("DetachStream = %08lx %s\n", hr, pointer(stream));
    ComPtr<IClosable> closable;
    writer.As(&closable);
    printf("Close = %08lx\n", closable->Close());
    printf("Close again = %08lx\n", closable->Close());
    printf("closed WriteByte = %08lx\n", writer->WriteByte(1));
    unstored(writer.Get(), "Close");
    buffer = (IBuffer *)NOWHERE;
    hr = writer->DetachBuffer(&buffer);
    printf("closed DetachBuffer = %08lx %s\n", hr, pointer(buffer));
    store("closed", writer.Get());
    stream = (IOutputStream *)NOWHERE;
    hr = writer->DetachStream(&stream);
    printf("closed DetachStream = %08lx %s\n", hr, pointer(stream));
}

static void place(const char *what, IRandomAccessStream *stream)
{
    UINT64 size = 0x77, position = 0x77;
    HRESULT a = stream->get_Size(&size), b = stream->get_Position(&position);
    printf("%s size = %08lx %llx position = %08lx %llx\n", what, a, size, b, position);
}

static void store_part()
{
    ComPtr<IDataWriterFactory> make;
    factory(WRITER, IID_PPV_ARGS(&make));
    ComPtr<IRandomAccessStream> stream = activate<IRandomAccessStream>(MEMORY);
    if (!make || !stream)
        return;
    ComPtr<IOutputStream> output;
    stream.As(&output);
    IDataWriter *none = (IDataWriter *)NOWHERE;
    HRESULT hr = make->CreateDataWriter(0, &none);
    printf("CreateDataWriter null = %08lx %s\n", hr, pointer(none));
    ComPtr<IDataWriter> writer;
    hr = make->CreateDataWriter(output.Get(), &writer);
    printf("CreateDataWriter = %08lx\n", hr);
    if (!writer)
        return;
    BYTE data[] = {1, 2, 3, 4, 5};
    writer->WriteBytes(5, data);
    unstored(writer.Get(), "WriteBytes");
    place("before", stream.Get());
    store("store", writer.Get());
    place("stored", stream.Get());
    store("nothing", writer.Get());
    writer->WriteBytes(3, data);
    flush("flush", writer.Get());
    unstored(writer.Get(), "FlushAsync");
    place("flushed", stream.Get());
    IOutputStream *detached = (IOutputStream *)NOWHERE;
    hr = writer->DetachStream(&detached);
    printf("DetachStream = %08lx %s same %d\n", hr, pointer(detached), detached == output.Get());
    detached = (IOutputStream *)NOWHERE;
    hr = writer->DetachStream(&detached);
    printf("DetachStream again = %08lx %s\n", hr, pointer(detached));
    unstored(writer.Get(), "DetachStream");
    store("detached", writer.Get());
    writer.Reset();
    place("writer gone", stream.Get());
    /* A writer let go with its stream. */
    make->CreateDataWriter(output.Get(), &writer);
    writer.Reset();
    place("writer let go with it", stream.Get());
    ComPtr<IRandomAccessStream> second = activate<IRandomAccessStream>(MEMORY);
    second.As(&output);
    make->CreateDataWriter(output.Get(), &writer);
    ComPtr<IClosable> closable;
    writer.As(&closable);
    printf("Close = %08lx\n", closable->Close());
    place("writer closed", second.Get());
}

typedef IAsyncOperationWithProgress<IBuffer *, UINT32> ReadOperation;
typedef IAsyncOperationWithProgressCompletedHandler<IBuffer *, UINT32> ReadHandler;
typedef IAsyncOperationWithProgress<UINT32, UINT32> WriteOperation;
typedef IAsyncOperationWithProgressCompletedHandler<UINT32, UINT32> WriteHandler;

static ComPtr<IBuffer> buffer_of(const BYTE *data, UINT32 n)
{
    ComPtr<IBuffer> out;
    ComPtr<IDataWriter> writer = activate<IDataWriter>(WRITER);
    writer->WriteBytes(n, (BYTE *)data);
    writer->DetachBuffer(&out);
    return out;
}
static ComPtr<IBuffer> room(UINT32 n)
{
    ComPtr<IBufferFactory> make;
    ComPtr<IBuffer> out;
    factory(L"Windows.Storage.Streams.Buffer", IID_PPV_ARGS(&make));
    if (make)
        make->Create(n, &out);
    return out;
}
static void write(const char *what, IOutputStream *stream, IBuffer *buffer)
{
    WriteOperation *operation = (WriteOperation *)NOWHERE;
    HRESULT hr = stream->WriteAsync(buffer, &operation);
    printf("%s WriteAsync = %08lx %s\n", what, hr, pointer(operation));
    if (FAILED(hr) || !operation || operation == NOWHERE)
        return;
    about(what, operation);
    finish<WriteHandler>(what, operation);
    UINT32 n = 0x77;
    hr = operation->GetResults(&n);
    printf("%s GetResults = %08lx %x\n", what, hr, n);
}
static void read(const char *what, IInputStream *stream, IBuffer *buffer, UINT32 count)
{
    ReadOperation *operation = (ReadOperation *)NOWHERE;
    HRESULT hr = stream->ReadAsync(buffer, count, InputStreamOptions_None, &operation);
    printf("%s ReadAsync = %08lx %s\n", what, hr, pointer(operation));
    if (FAILED(hr) || !operation || operation == NOWHERE)
        return;
    about(what, operation);
    finish<ReadHandler>(what, operation);
    IBuffer *got = (IBuffer *)NOWHERE;
    hr = operation->GetResults(&got);
    printf("%s GetResults = %08lx %s same %d\n", what, hr, pointer(got), got == buffer);
    bytes_of(what, got);
}

static void stream_part()
{
    ComPtr<IRandomAccessStream> stream = activate<IRandomAccessStream>(MEMORY);
    if (!stream)
        return;
    boolean can_read = 0x77, can_write = 0x77;
    stream->get_CanRead(&can_read);
    stream->get_CanWrite(&can_write);
    printf("CanRead %x CanWrite %x\n", can_read, can_write);
    place("new", stream.Get());
    ComPtr<IOutputStream> output;
    ComPtr<IInputStream> input;
    stream.As(&output);
    stream.As(&input);
    BYTE data[] = {1, 2, 3, 4, 5, 6, 7, 8};
    write("write", output.Get(), buffer_of(data, 8).Get());
    place("written", stream.Get());
    write("write null", output.Get(), 0);
    read("at the end", input.Get(), room(4).Get(), 4);
    printf("Seek 2 = %08lx\n", stream->Seek(2));
    place("sought", stream.Get());
    read("read 4", input.Get(), room(4).Get(), 4);
    place("read", stream.Get());
    read("read over", input.Get(), room(4).Get(), 5);
    printf("Seek 20 = %08lx\n", stream->Seek(20));
    place("past", stream.Get());
    read("past", input.Get(), room(4).Get(), 4);
    write("past", output.Get(), buffer_of(data, 2).Get());
    place("written past", stream.Get());
    stream->Seek(6);
    read("the gap", input.Get(), room(20).Get(), 20);
    printf("put_Size 4 = %08lx\n", stream->put_Size(4));
    place("cut", stream.Get());
    printf("put_Size 6 = %08lx\n", stream->put_Size(6));
    place("grown", stream.Get());
    ComPtr<IInputStream> part;
    printf("GetInputStreamAt 1 = %08lx\n", stream->GetInputStreamAt(1, &part));
    about("input", part.Get());
    if (part)
        read("input", part.Get(), room(8).Get(), 8);
    ComPtr<IOutputStream> into;
    printf("GetOutputStreamAt 2 = %08lx\n", stream->GetOutputStreamAt(2, &into));
    about("output", into.Get());
    if (into)
        write("output", into.Get(), buffer_of(data + 5, 1).Get());
    place("parts", stream.Get());
    ComPtr<IRandomAccessStream> clone;
    printf("CloneStream = %08lx\n", stream->CloneStream(&clone));
    about("clone", clone.Get());
    if (clone) {
        place("clone", clone.Get());
        ComPtr<IInputStream> from;
        clone.As(&from);
        read("clone", from.Get(), room(8).Get(), 8);
        clone->put_Size(3);
        place("after the clone's put_Size", stream.Get());
    }
    ComPtr<IClosable> closable;
    stream.As(&closable);
    printf("Close = %08lx\n", closable->Close());
    printf("Close again = %08lx\n", closable->Close());
    place("closed", stream.Get());
    printf("closed Seek = %08lx\n", stream->Seek(0));
    write("closed", output.Get(), buffer_of(data, 2).Get());
    read("closed", input.Get(), room(4).Get(), 4);
    if (clone)
        place("clone of a closed one", clone.Get());
}

typedef IAsyncOperation<IRandomAccessStreamWithContentType *> OpenOperation;
typedef IAsyncOperationCompletedHandler<IRandomAccessStreamWithContentType *> OpenHandler;

static void reference_part()
{
    ComPtr<IRandomAccessStreamReferenceStatics> make;
    factory(REFERENCE, IID_PPV_ARGS(&make));
    ComPtr<IRandomAccessStream> stream = activate<IRandomAccessStream>(MEMORY);
    if (!make || !stream)
        return;
    IRandomAccessStreamReference *made = (IRandomAccessStreamReference *)NOWHERE;
    HRESULT hr = make->CreateFromStream(0, &made);
    printf("CreateFromStream null = %08lx %s\n", hr, pointer(made));
    made = (IRandomAccessStreamReference *)NOWHERE;
    hr = make->CreateFromUri(0, &made);
    printf("CreateFromUri null = %08lx %s\n", hr, pointer(made));
    made = (IRandomAccessStreamReference *)NOWHERE;
    hr = make->CreateFromFile(0, &made);
    printf("CreateFromFile null = %08lx %s\n", hr, pointer(made));
    ComPtr<IOutputStream> output;
    stream.As(&output);
    BYTE data[] = {1, 2, 3, 4, 5};
    write("write", output.Get(), buffer_of(data, 5).Get());
    ComPtr<IRandomAccessStreamReference> reference;
    printf("CreateFromStream = %08lx\n", make->CreateFromStream(stream.Get(), &reference));
    about("reference", reference.Get());
    for (int turn = 0; reference && turn < 2; turn++) {
        OpenOperation *operation = (OpenOperation *)NOWHERE;
        hr = reference->OpenReadAsync(&operation);
        printf("OpenReadAsync = %08lx %s\n", hr, pointer(operation));
        if (FAILED(hr) || !operation || operation == NOWHERE)
            break;
        about("open", operation);
        finish<OpenHandler>("open", operation);
        ComPtr<IRandomAccessStreamWithContentType> opened;
        printf("open GetResults = %08lx\n", operation->GetResults(&opened));
        about("opened", opened.Get());
        if (!opened)
            break;
        ComPtr<IContentTypeProvider> type;
        opened.As(&type);
        HSTRING text = 0;
        hr = type ? type->get_ContentType(&text) : E_NOINTERFACE;
        printf("ContentType = %08lx %s\n", hr, narrow(text).c_str());
        ComPtr<IRandomAccessStream> as_stream;
        opened.As(&as_stream);
        boolean can_write = 0x77;
        as_stream->get_CanWrite(&can_write);
        printf("opened CanWrite %x\n", can_write);
        place("opened", as_stream.Get());
        ComPtr<IInputStream> input;
        opened.As(&input);
        read("opened", input.Get(), room(3).Get(), 3);
        place("the first", stream.Get());
        ComPtr<IOutputStream> into;
        opened.As(&into);
        if (into)
            write("opened", into.Get(), buffer_of(data, 1).Get());
    }
}

int main(int argc, char **argv)
{
    if (argc < 3)
        return 2;
    setvbuf(stdout, 0, _IONBF, 0);
    printf("## %s %s\n", argv[1], argv[2]);
    RoInitialize(strcmp(argv[2], "sta") ? RO_INIT_MULTITHREADED : RO_INIT_SINGLETHREADED);
    if (!strcmp(argv[1], "classes"))
        classes();
    else if (!strcmp(argv[1], "writer"))
        writer_part();
    else if (!strcmp(argv[1], "store"))
        store_part();
    else if (!strcmp(argv[1], "stream"))
        stream_part();
    else if (!strcmp(argv[1], "reference"))
        reference_part();
    TerminateProcess(GetCurrentProcess(), 0);
    return 0;
}
