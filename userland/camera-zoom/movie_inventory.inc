// SPDX-License-Identifier: MIT
// The includer provides a small read-only plist interface: MovieValue, mvGet,
// mvMapCount/mvArrayCount (-1 for wrong type), mvAt, mvString, mvInt, mvBool.
// No CameraUI enum or capability is inferred from a still's dimensions or an
// inactive constituent's graph-only stream format.
static unsigned movieDeviceIndex(MovieValue name)
{
    static const char *const names[] = {"Back Camera", "Back Ultra Wide Camera",
        "Back Telephoto Camera", "Back Dual Camera", "Back Dual Wide Camera",
        "Back Triple Camera", "Front Camera"};
    for (unsigned i = 0; i < 7; ++i) if (mvString(name, names[i])) return i;
    return 7;
}

// All mode lists are strict sets: unknown/non-string or duplicate rows fail closed.
static int mvModeMask(MovieValue list,const char *const *known,unsigned count) {
    int n=mvArrayCount(list);
    if(n<0 || (unsigned)n>count)return -1;
    unsigned seen=0;
    for(int i=0;i<n;++i) {
        unsigned j=0;
        while(j<count && !mvString(mvAt(list,i),known[j]))++j;
        if(j==count || (seen&(1u<<j)))return -1;
        seen|=1u<<j;
    }
    return (int)seen;
}
static const char *const privateModeNames[]={"1080p30","1080p60","2160p30","2160p60","1080p24","2160p24"};
static unsigned mvPrivateModeMask(MovieValue list) {
    int mask=mvModeMask(list,privateModeNames,6);
    return mask>0?(unsigned)mask:0;
}
static unsigned mvVerifiedRoleModes(MovieValue row) {
    static const char *const known[]={"720p24","720p30","720p60","1080p24",
        "1080p30","1080p60","2160p24","2160p30","2160p60"};
    int mask=mvModeMask(mvGet(row,"formats"),known,9);
    // Positively corroborate the ordinary HD30 fallback on every member.
    if(mask<0 || !(mask&(1<<4)) || !mvString(mvGet(row,"inventoryState"),"enumerated"))return 0;
    return ((unsigned)mask>>4 & 3u)|((unsigned)mask>>5 & 12u)|
        ((unsigned)mask<<1 & 16u)|((unsigned)mask>>1 & 32u);
}

static bool mvExactMovieGraphRow(MovieValue fmts,MovieValue streams,
                            const char *mode,int w,int h,int rate)
{
    MovieValue f=mvGet(fmts,mode), s=mvGet(streams,mode);
    return mvString(mvGet(f,"CaptureStreamFormat"),mode) &&
        mvInt(mvGet(f,"Width"),w) && mvInt(mvGet(f,"Height"),h) &&
        mvInt(mvGet(f,"MinFrameRate"),rate) && mvInt(mvGet(f,"MaxFrameRate"),rate) &&
        mvInt(mvGet(f,"MaxFrameRateOverride"),rate) &&
        mvInt(mvGet(s,"SensorWidth"),w) && mvInt(mvGet(s,"SensorHeight"),h) &&
        mvInt(mvGet(s,"MaxFrameRate"),rate);
}

static bool mvExactMovieRow(MovieValue fmts,MovieValue streams,MovieValue presets,
                            const char *mode,const char *preset,int w,int h,int rate)
{
    MovieValue p=mvGet(presets,preset);
    return mvExactMovieGraphRow(fmts,streams,mode,w,h,rate) &&
        mvString(mvGet(p,"DeviceFormat"),mode) &&
        mvInt(mvGet(p,"MinFrameRate"),rate) && mvInt(mvGet(p,"MaxFrameRate"),rate);
}

static bool mvNoGraphPreset(const char *key,MovieValue row,MovieValue mode) {
    (void)key;
    const char *name=mvText(mode);
    return name && !mvString(mvGet(row,"DeviceFormat"),name);
}
static int mvPrivateStandbyMask(MovieValue dev,unsigned privateModes) {
    static const char *const names[]={"1080p30","1080p60","2160p24","2160p30","2160p60","1080p24"};
    MovieValue standby=mvGet(dev,"iDroidStandbyVideoModes");
    int mask=standby?mvModeMask(standby,names,6):0;
    if(mask<0 || ((unsigned)mask&3u&~privateModes) || ((mask&32) && !(privateModes&16u)))return -1;
    return (mask&3)|((mask>>1)&12)|((mask>>1)&16)|((mask<<3)&32);
}
static bool mvExactPrivateBacking(MovieValue fmts,MovieValue streams,MovieValue presets,
                                const char *mode,const char *preset,int w,int h,int rate)
{
    return mvExactMovieGraphRow(fmts,streams,mode,w,h,rate) && !mvGet(presets,preset) &&
        mvEveryRow(presets,mvNoGraphPreset,mvGet(mvGet(fmts,mode),"CaptureStreamFormat"));
}
// Validate the complete group, including a matching underlying AV *and* Fig
// format on every constituent. A dormant member's backing row has no physical
// preset and is not native support. The role table stays independent.
static bool readS26NativeOnlyPicker(MovieValue profile) {
    return mvBool(mvGet(profile,"iDroidS26UltraMovieInventory"),true);
}
static unsigned readPrivateGraphModes(MovieValue profile) {
    const char *key="iDroidExperimentalPrivateLogicalVideoModes";
    // New profiles separate verified inventory from legacy picker settings.
    // Keep old opt-in profile compatibility during staged-runtime migrations.
    if(!readS26NativeOnlyPicker(profile) &&
       !(mvBool(mvGet(profile,"iDroidMoviePALSupported"),false) &&
         mvBool(mvGet(profile,"iDroidNormalMovie30And60Only"),true))) return 0;
    unsigned modes=mvPrivateModeMask(mvGet(profile,key));
    if(!modes || ((modes&48u) && !readS26NativeOnlyPicker(profile)))return 0;
    MovieValue devices=mvGet(profile,"AVCaptureDevices");
    int count=mvArrayCount(devices);unsigned seen=0;
    if(count<4||count>8)return false;
    for(int i=0;i<count;++i){
        MovieValue dev=mvAt(devices,i);unsigned index=movieDeviceIndex(mvGet(dev,"uniqueName"));
        MovieValue local=mvGet(dev,key);
        if(index<=2 || index==5){
            unsigned bit=1u<<index;
            if((seen&bit) || mvPrivateModeMask(local)!=modes)return false;
            seen|=bit;
            MovieValue ms=mvGet(dev,"MultiStream"), fmts=mvGet(ms,"AVCaptureDeviceFormats");
            MovieValue streams=mvGet(ms,"FigCaptureStreamFormats"),presets=mvGet(ms,"AVCaptureSessionPresets");
            static const char *const presetNames[]={"AVCaptureSessionPreset1080p30","AVCaptureSessionPreset1080p60",
                "AVCaptureSessionPreset2160p30","AVCaptureSessionPreset2160p60",
                "AVCaptureSessionPreset1080p24","AVCaptureSessionPreset2160p24"};
            unsigned native=modes;
            if(index!=5){
                static const unsigned masks[]={2,8,48};
                static const char *const roleKeys[]={"","1","2","3","4","5"};
                MovieValue table=mvGet(dev,"iDroidVideoModesByRole");
                for(unsigned role=1;role<=5;++role)if(masks[index]&(1u<<role)){
                    unsigned verified=mvVerifiedRoleModes(mvGet(table,roleKeys[role]));
                    if(!verified)return 0;
                    native &= verified;
                }
                int standby=mvPrivateStandbyMask(dev,modes);
                if(standby<0 || ((unsigned)standby&modes)!=(modes&~native))return 0;
            }
            for(unsigned j=0;j<6;++j)if(modes&(1u<<j)){
                bool hd=j<2 || j==4;
                int w=hd?1920:3840,h=hd?1080:2160,rate=j>=4?24:(j&1)?60:30;
                const char *name=privateModeNames[j],*preset=presetNames[j];
                if(native&(1u<<j) ? !mvExactMovieRow(fmts,streams,presets,name,preset,w,h,rate) :
                    !mvExactPrivateBacking(fmts,streams,presets,name,preset,w,h,rate))return 0;
            }
        }else if(local)return false;
    }
    return seen==39?modes:0; // Wide, Ultra, Tele and Triple only
}
