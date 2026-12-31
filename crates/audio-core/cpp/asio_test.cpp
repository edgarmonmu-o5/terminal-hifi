// Standalone test executable. No changes to the registry or audio endpoints.
// Include the host in this translation unit so the injected driver never
// becomes part of the public DLL or a runtime configuration option.
#include "asio_host.cpp"
#include <cassert>

namespace {
struct TestDriver final : Driver {
    long kind = 33;
    long size = 1024;
    double hz = 48000;
    bool released = false, disposed = false, stopped = false;
    bool supportsDsd = true;
    Callbacks callbacks{};
    unsigned char samples[2][2][4096]{};
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID,void**) override {return E_NOINTERFACE;}
    ULONG STDMETHODCALLTYPE AddRef() override {return 1;}
    ULONG STDMETHODCALLTYPE Release() override {released=true;return 0;}
    long init(void*) override {return 1;}
    void name(char*) override {}
    long version() override {return 2;}
    void error(char*) override {}
    long start() override {callbacks.swap(0,0);return 0;}
    long stop() override {stopped=true;return 0;}
    long channels(long* in,long* out) override {*in=0;*out=2;return 0;}
    long latency(long*,long*) override {return 0;}
    long sizes(long* min,long* max,long* preferred,long* step) override {
        *min=128;*max=1024;*preferred=size;*step=1;return 0;
    }
    long canRate(double) override {return 0;}
    long rate(double* out) override {*out=hz;return 0;}
    long setRate(double v) override {hz=v;return 0;}
    long clocks(void*,long*) override {return 0;}
    long clock(long) override {return 0;}
    long position(void*,void*) override {return 0;}
    long channel(Channel* info) override {info->type=kind;return 0;}
    long create(Buffer* out,long channels,long n,Callbacks* cb) override {
        assert(n==size && channels==2);
        callbacks=*cb;
        for(int i=0;i<2;i++)for(int bank=0;bank<2;bank++)out[i].bank[bank]=samples[i][bank];
        return 0;
    }
    long dispose() override {disposed=true;return 0;}
    long panel() override {return 0;}
    long future(long op,void* arg) override {
        assert(op==0x23111961);
        if(static_cast<Format*>(arg)->kind && !supportsDsd)return -1000;
        return 0x3f4847a0;
    }
    long ready() override {return 0;}
};
Host* openTest(TestDriver& driver, bool dsd, long& frames, long& stage) {
    HRESULT hr=CoInitializeEx(nullptr,COINIT_APARTMENTTHREADED);
    assert(SUCCEEDED(hr));
    auto host=new Host;
    host->driver=&driver;
    long type=0;
    return configure(host,2,dsd?2822400:48000,dsd,&frames,&type,&stage);
}
void writeTest(void* ctx,void** planes) {
    int& index=*static_cast<int*>(ctx);
    for(int c=0;c<2;c++) static_cast<unsigned char*>(planes[c])[0]=static_cast<unsigned char>(1+c+2*index);
    ++index;
}
}
int main(){
    long frames=0,stage=0;
    for(long type:{16,17,18,27,32,33}){
        TestDriver driver;
        driver.kind=type;
        Host* host=openTest(driver,type>=32,frames,stage);
        assert(host && frames==(type>=32?64:1024));
        int count=0;
        assert(th_asio_start(host,&count,writeTest));
        driver.callbacks.time(nullptr,1,0);
        assert(count==2 && driver.samples[0][0][0]==1 && driver.samples[1][1][0]==4);
        driver.callbacks.rate(driver.hz);
        assert(th_asio_poll(host));
        driver.callbacks.message(3,0,nullptr,nullptr);
        assert(!th_asio_poll(host));
        th_asio_close(host);
        driver.callbacks.swap(0,0);
        assert(count==2 && driver.stopped && driver.disposed && driver.released);
    }
    TestDriver unsupported, misaligned, pcm;
    unsupported.supportsDsd=false;
    assert(!openTest(unsupported,true,frames,stage) && stage==4 && unsupported.released);
    misaligned.size=1023;
    assert(!openTest(misaligned,true,frames,stage) && stage==7 && misaligned.released);
    pcm.kind=18;
    assert(!openTest(pcm,true,frames,stage) && stage==9 && pcm.released);
}
