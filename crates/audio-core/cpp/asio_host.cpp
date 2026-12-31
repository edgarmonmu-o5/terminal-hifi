// Windows x64 ASIO host. Local ABI declarations only. The driver is loaded
// exclusively by its registered COM class, never by a path from the UI.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <objbase.h>
#include <atomic>
#include <array>
#include <cstring>
#include <new>

namespace thfi_asio {
#pragma pack(push,4)
struct Channel {long channel,input,active,group,type; char label[32];};
struct Buffer {long input,channel;void* bank[2];};
struct Callbacks {
 void (*swap)(long,long);
 void (*rate)(double);
 long (*message)(long,long,void*,double*);
 void* (*time)(void*,long,long);
};
struct Format {long kind; char reserved[508];};
#pragma pack(pop)
// Methods must follow the Windows ASIO driver vtable order after IUnknown.
struct Driver: IUnknown {
 virtual long init(void*)=0;
 virtual void name(char*)=0;
 virtual long version()=0;
 virtual void error(char*)=0;
 virtual long start()=0;
 virtual long stop()=0;
 virtual long channels(long*,long*)=0;
 virtual long latency(long*,long*)=0;
 virtual long sizes(long*,long*,long*,long*)=0;
 virtual long canRate(double)=0;
 virtual long rate(double*)=0;
 virtual long setRate(double)=0;
 virtual long clocks(void*,long*)=0;
 virtual long clock(long)=0;
 virtual long position(void*,void*)=0;
 virtual long channel(Channel*)=0;
 virtual long create(Buffer*,long,long,Callbacks*)=0;
 virtual long dispose()=0;
 virtual long panel()=0;
 virtual long future(long,void*)=0;
 virtual long ready()=0;
};
}
using namespace thfi_asio;
namespace {
using Render=void(*)(void*,void**);
struct Host {
 Driver* driver=nullptr;
 std::array<Buffer,32> buffers{};
 Callbacks cb{};
 long count=0;
 double current_rate=0;
 bool allocated=false,running=false,notify=false;
 std::atomic_bool reset{false};
 void* ctx=nullptr;
 Render render=nullptr;
};
std::atomic<Host*> active{nullptr};
std::atomic<unsigned> users{0};
std::atomic_flag busy=ATOMIC_FLAG_INIT;
static_assert(sizeof(Channel)==52 && sizeof(Buffer)==24 && sizeof(Format)==512);
static_assert(std::atomic_bool::is_always_lock_free && std::atomic<Host*>::is_always_lock_free && std::atomic<unsigned>::is_always_lock_free);
void swap(long half,long){
 if(half<0||half>1)return;
 ++users;
 Host* h=active.load();
 if(h&&!busy.test_and_set()){
  void* planes[32];
  for(long c=0;c<h->count;++c)planes[c]=h->buffers[c].bank[half];
  h->render(h->ctx,planes);
  if(h->notify)h->driver->ready();
  busy.clear();
 }
 --users;
}
void changed(double hz){
 ++users;
 if(auto h=active.load();h && h->current_rate!=hz)h->reset.store(true);
 --users;
}
long message(long op,long value,void*,double*){
 if(op==1)return value==2||value==3||value==4||value==5;
 if(op==2)return 2;
 if(op>=3&&op<=5){changed(0);return 1;}
 return 0;
}
void* timing(void*,long half,long direct){swap(half,direct);return nullptr;}
bool clsid(const wchar_t* name,CLSID& id){
 HKEY root;
 if(RegOpenKeyExW(HKEY_LOCAL_MACHINE,L"SOFTWARE\\ASIO",0,KEY_READ,&root))return false;
 wchar_t text[80]={};DWORD size=sizeof(text);
 auto err=RegGetValueW(root,name,L"CLSID",RRF_RT_REG_SZ,nullptr,text,&size);
 RegCloseKey(root);
 return !err&&SUCCEEDED(CLSIDFromString(text,&id));
}
}
extern "C" long th_asio_list(unsigned index,wchar_t* name){
 HKEY key;
 if(RegOpenKeyExW(HKEY_LOCAL_MACHINE,L"SOFTWARE\\ASIO",0,KEY_READ,&key))return 0;
 DWORD n=256;
 auto result=RegEnumKeyExW(key,index,name,&n,nullptr,nullptr,nullptr,nullptr);
 RegCloseKey(key);
 if(result)return 0;
 CLSID id;return clsid(name,id)?1:-1;
}
extern "C" void th_asio_close(Host* h){
 if(!h)return;
 if(h->running)h->driver->stop();
 Host* expected=h;
 if(active.compare_exchange_strong(expected,nullptr))while(users.load())Sleep(1);
 if(h->allocated)h->driver->dispose();
 if(h->driver)h->driver->Release();
 delete h;
 CoUninitialize();
}
static Host* configure(Host* h,long channels,long hz,long dsd,long* frames,long* type,long* stage){
 auto fail=[&](long s)->Host*{*stage=s;th_asio_close(h);return nullptr;};
 auto d=h->driver;
 if(!d->init(GetDesktopWindow()))return fail(3);
 Format f{};f.kind=dsd;
 auto e=d->future(0x23111961,&f);
 if(dsd&&((e!=0x3f4847a0&&e!=0)||f.kind!=1))return fail(4);
 double rate=0;
 if(d->rate(&rate)||rate!=hz){if(d->setRate(hz)||d->rate(&rate)||rate!=hz)return fail(5);}
 h->current_rate=rate;
 long inputs=0,outputs=0,low=0,high=0,size=0,step=0;
 if(d->channels(&inputs,&outputs)||outputs<channels)return fail(6);
 if(d->sizes(&low,&high,&size,&step)||size<1||size<low||size>high||size>16777216||(dsd&&size%16))return fail(7);
 *frames=dsd?size/16:size;
 for(long c=0;c<channels;++c){
  Channel info{};info.channel=c;
  if(d->channel(&info)||(c&&*type!=info.type))return fail(8);
  *type=info.type;
  if(dsd?(*type!=32&&*type!=33):(*type!=16&&*type!=17&&*type!=18&&*type!=27))return fail(9);
  h->buffers[c].channel=c;
 }
 h->count=channels;h->cb={swap,changed,message,timing};
 if(d->create(h->buffers.data(),channels,size,&h->cb))return fail(10);
 h->allocated=true;
 for(long c=0;c<channels;++c)for(auto p:h->buffers[c].bank)if(!p)return fail(11);
 h->notify=d->ready()==0;
 return h;
}
extern "C" Host* th_asio_open(const wchar_t* name,long channels,long hz,long dsd,long* frames,long* type,long* stage){
 *stage=1;
 CLSID id;if(channels<1||channels>32||!clsid(name,id)||FAILED(CoInitializeEx(nullptr,COINIT_APARTMENTTHREADED)))return nullptr;
 auto h=new(std::nothrow) Host;
 if(!h){CoUninitialize();return nullptr;}
 void* object=nullptr;
 if(FAILED(CoCreateInstance(id,nullptr,CLSCTX_INPROC_SERVER,id,&object))||!object){
  *stage=2;th_asio_close(h);return nullptr;
 }
 h->driver=static_cast<Driver*>(object);
 return configure(h,channels,hz,dsd,frames,type,stage);
}
extern "C" long th_asio_start(Host* h,void* ctx,Render render){
 h->ctx=ctx;h->render=render;
 Host* empty=nullptr;
 if(!active.compare_exchange_strong(empty,h))return 0;
 h->running=h->driver->start()==0;
 return h->running;
}
extern "C" long th_asio_poll(Host* h){
 MSG msg;
 while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)){TranslateMessage(&msg);DispatchMessageW(&msg);}
 return !h->reset.load();
}
