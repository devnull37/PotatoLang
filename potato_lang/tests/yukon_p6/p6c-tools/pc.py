import ctypes,os,struct,time
libc=ctypes.CDLL(None,use_errno=True)
class Attr(ctypes.Structure):
    _fields_=[('type',ctypes.c_uint32),('size',ctypes.c_uint32),('config',ctypes.c_uint64),('sample_period',ctypes.c_uint64),('sample_type',ctypes.c_uint64),('read_format',ctypes.c_uint64),('flags',ctypes.c_uint64),('wakeup',ctypes.c_uint32),('bp_type',ctypes.c_uint32),('bp_addr',ctypes.c_uint64),('bp_len',ctypes.c_uint64),('pad',ctypes.c_uint64*8)]
def opener(cfg,pid):
    a=Attr(); a.type=0; a.size=ctypes.sizeof(Attr); a.config=cfg
    a.flags=(1<<0)|(1<<1)|(1<<5)|(1<<6)|(1<<12)   # disabled, inherit, excl kernel, excl hv, enable_on_exec
    fd=libc.syscall(298,ctypes.byref(a),pid,-1,-1,0)
    if fd<0: raise OSError(ctypes.get_errno(),'perf_event_open')
    return fd
def run(cmd,env,cpu=None):
    """returns (instructions, cycles, wall_ms)"""
    r,w=os.pipe()
    pid=os.fork()
    if pid==0:
        os.close(w); os.read(r,1)
        if cpu is not None: os.sched_setaffinity(0,{cpu})
        fd=os.open('/dev/null',os.O_WRONLY); os.dup2(fd,1); os.dup2(fd,2)
        os.execve(cmd[0],cmd,env)
    os.close(r)
    fi=opener(1,pid); fc=opener(0,pid)
    t=time.perf_counter(); os.write(w,b'x'); os.close(w)
    os.waitpid(pid,0); wall=(time.perf_counter()-t)*1000
    i=struct.unpack('Q',os.read(fi,8))[0]; c=struct.unpack('Q',os.read(fc,8))[0]
    os.close(fi); os.close(fc)
    return i,c,wall
if __name__=='__main__':
    import sys
    print(run(sys.argv[1:],dict(os.environ)))
