// Test driver for the original game: runs console lines from a file and writes a timed log. Changes nothing in the game by itself.
// Files, in the game folder: LuckDriver.in.txt (picked up and removed), LuckDriver.log
// Lines: a console command, or  !log text | !wait frames | !waitload | !quit
#include <windows.h>
#include <cstdio>
#include <string>
#include <deque>
typedef unsigned int U;
struct PluginInfo{U infoVersion;const char*name;U version;};
struct NVSE{U nvse,runtime,editor,isEditor;void*reg;void*opbase;void*(*Query)(U);U(*Handle)();};
struct Console{U version;bool(*Run)(const char*,void*);bool(*Run2)(const char*,void*,bool);};
struct Msg{const char*sender;U type,len;void*data;};
struct Messaging{U version;bool(*Listen)(U,const char*,void(*)(Msg*));};
static Console*con;static LARGE_INTEGER f,t0;static FILE*lg;static std::deque<std::string>q;static U frame,waitf;static bool waitload;
static double ms(){LARGE_INTEGER n;QueryPerformanceCounter(&n);return (n.QuadPart-t0.QuadPart)*1000.0/f.QuadPart;}
static void L(const char*s){if(lg){fprintf(lg,"%.1f\t%u\t%s\n",ms(),frame,s);fflush(lg);}}
// Asks Windows for its finest timer in this process, so short waits don't last longer than asked. An ordinary Windows call.
static void finestTimer(){typedef long(__stdcall*Q)(U*,U*,U*);typedef long(__stdcall*S)(U,unsigned char,U*);HMODULE n=GetModuleHandleA("ntdll.dll");Q q=(Q)GetProcAddress(n,"NtQueryTimerResolution");S s=(S)GetProcAddress(n,"NtSetTimerResolution");
  U lo=0,hi=0,cur=0;if(!q||!s||q(&lo,&hi,&cur))return;U now=0;s(hi,1,&now);char b[120];sprintf_s(b,"timer was %.3f ms, asked for %.3f ms, now %.3f ms",cur/1e4,hi/1e4,now/1e4);L(b);}
static double beat;
static void tick(){ if(ms()-beat>=10000){beat=ms();L("heartbeat");}
  if(!frame++)L("first game loop");
  if(!(frame%2)&&GetFileAttributesA("LuckDriver.in.txt")!=INVALID_FILE_ATTRIBUTES){
    if(MoveFileExA("LuckDriver.in.txt","LuckDriver.run.txt",MOVEFILE_REPLACE_EXISTING)){
      if(FILE*in=fopen("LuckDriver.run.txt","r")){char b[2048];while(fgets(b,sizeof b,in)){std::string s(b);while(s.size()&&(s.back()=='\n'||s.back()=='\r'))s.pop_back();if(s.size())q.push_back(s);}fclose(in);}}}
  if(waitf){waitf--;return;} if(waitload)return;
  while(!q.empty()){std::string s=q.front();q.pop_front();
    if(s.rfind("!log ",0)==0)L(s.c_str()+5);
    else if(s.rfind("!wait ",0)==0){waitf=atoi(s.c_str()+6);return;}
    else if(s=="!waitload"){waitload=true;return;}
    else if(s=="!quit"){L("quit");con->Run2("qqq",0,true);return;}
    else{bool ok=con->Run2(s.c_str(),0,false);L((std::string(ok?"ran: ":"FAILED: ")+s).c_str());}}
}
static void onMsg(Msg*m){switch(m->type){case 20:tick();break;case 18:L("game data loaded");break;case 6:L("save load started");break;case 8:L("save load finished");waitload=false;break;case 14:L("new game");waitload=false;break;case 1:case 7:L("exit");break;}}
extern "C" __declspec(dllexport) bool NVSEPlugin_Query(const NVSE*n,PluginInfo*i){i->infoVersion=1;i->name="LuckDriver";i->version=1;return !n->isEditor;}
extern "C" __declspec(dllexport) bool NVSEPlugin_Load(NVSE*n){
  QueryPerformanceFrequency(&f);QueryPerformanceCounter(&t0);lg=_fsopen("LuckDriver.log","w",0x20);L("plugin loaded");finestTimer();
  con=(Console*)n->Query(1);Messaging*m=(Messaging*)n->Query(2);if(!con||con->version<3||!m)return false;
  return m->Listen(n->Handle(),"NVSE",onMsg);}
