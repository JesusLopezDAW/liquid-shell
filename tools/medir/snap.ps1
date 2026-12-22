# Desglose de la memoria de un proceso: montones, regiones, pilas, hilos y módulos.
# Uso:  . .\snap.ps1; [Snap]::Tomar(<pid>, $true)     (solo lee; el proceso no puede estar elevado)
# Con el montón por segmentos (0.2.13 en adelante), parte de los montones sale en «otras».
# Versión adaptada: probada.
Add-Type -TypeDefinition @"
using System; using System.Text; using System.Linq; using System.Collections.Generic; using System.Runtime.InteropServices;
public class Snap {
 [StructLayout(LayoutKind.Sequential)] public struct MBI { public ulong Base, AllocBase; public uint AllocProt; public uint pad; public ulong Size; public uint State, Prot, Type; public uint pad2; }
 [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a,bool i,int p);
 [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
 [DllImport("kernel32.dll")] static extern IntPtr VirtualQueryEx(IntPtr h,ulong a,out MBI m,IntPtr n);
 [DllImport("kernel32.dll")] static extern bool ReadProcessMemory(IntPtr h,ulong a,byte[] b,IntPtr n,out IntPtr r);
 [DllImport("kernel32.dll")] static extern IntPtr OpenThread(uint a,bool i,int t);
 [DllImport("ntdll.dll")] static extern int NtQueryInformationThread(IntPtr h,int c,byte[] b,int n,IntPtr r);
 [DllImport("user32.dll")] static extern uint GetGuiResources(IntPtr h,uint f);
 public class Mod { public string N; public ulong A; public ulong S; }
 public static List<string> Modulos=new List<string>();
 static byte[] Rd(IntPtr h,ulong a,int n){ var b=new byte[n]; IntPtr r; return ReadProcessMemory(h,a,b,(IntPtr)n,out r)?b:null; }
 static string MB(double x){ return (x/1048576.0).ToString("0.0",System.Globalization.CultureInfo.InvariantCulture); }
 public static string Tomar(int pid,bool detalle){
  var p=System.Diagnostics.Process.GetProcessById(pid); IntPtr h=OpenProcess(0x410,false,pid); if(h==IntPtr.Zero) return "sin acceso"; var o=new StringBuilder();
  var mods=new List<Mod>(); foreach(System.Diagnostics.ProcessModule m in p.Modules) mods.Add(new Mod{N=m.ModuleName.ToLower(),A=(ulong)m.BaseAddress.ToInt64(),S=(ulong)m.ModuleMemorySize}); mods=mods.OrderBy(m=>m.A).ToList(); Modulos=mods.Select(m=>m.N).Distinct().OrderBy(x=>x).ToList();
  Func<ulong,string> En=a=>{ int lo=0,hi=mods.Count-1; while(lo<=hi){ int k=(lo+hi)/2; if(a<mods[k].A) hi=k-1; else if(a>=mods[k].A+mods[k].S) lo=k+1; else return mods[k].N; } return null; };
  var pilas=new HashSet<ulong>(); var hilos=new List<string>();
  foreach(System.Diagnostics.ProcessThread t in p.Threads){ IntPtr th=OpenThread(0x40,false,t.Id); if(th==IntPtr.Zero) continue; var b=new byte[48]; if(NtQueryInformationThread(th,0,b,48,IntPtr.Zero)==0){ ulong teb=BitConverter.ToUInt64(b,8); var d=Rd(h,teb+0x1478,8); if(d!=null) pilas.Add(BitConverter.ToUInt64(d,0)); } var s=new byte[8]; if(NtQueryInformationThread(th,9,s,8,IntPtr.Zero)==0) hilos.Add(En(BitConverter.ToUInt64(s,0))??"?"); CloseHandle(th); }
  ulong at=0; double heap=0,pila=0,otra=0,imgp=0,map=0; var al=new Dictionary<ulong,List<MBI>>(); MBI q;
  while(VirtualQueryEx(h,at,out q,(IntPtr)48)!=IntPtr.Zero){ if(q.State==0x1000){ if(q.Type==0x20000){ List<MBI> l; if(!al.TryGetValue(q.AllocBase,out l)) al[q.AllocBase]=l=new List<MBI>(); l.Add(q); } else if(q.Type==0x1000000){ if((q.Prot&0xCC)!=0) imgp+=q.Size; } else map+=q.Size; } ulong nx=q.Base+q.Size; if(nx<=at) break; at=nx; }
  var montones=new Dictionary<ulong,double[]>(); var hm=new Dictionary<ulong,Dictionary<string,int>>(); var otras=new List<Tuple<double,double,ulong,uint,string>>(); double cero=0;
  foreach(var kv in al){ double tam=kv.Value.Sum(m=>(double)m.Size); if(pilas.Contains(kv.Key)){ pila+=tam; continue; }
   ulong hp=0; var hd=Rd(h,kv.Key,48); if(hd!=null&&BitConverter.ToUInt32(hd,16)==0xFFEEFFEE) hp=BitConverter.ToUInt64(hd,40); else if(hd!=null&&BitConverter.ToUInt32(hd,16)==0xDDEEDDEE) hp=kv.Key;
   double z=0; var cnt=new Dictionary<string,int>();
   if(detalle&&(hp!=0||tam>=131072)) foreach(var m in kv.Value){ if((m.Prot&0x101)!=0) continue; ulong a=m.Base,e=m.Base+m.Size; while(a<e){ int n=(int)Math.Min((ulong)1048576,e-a); var b=Rd(h,a,n); if(b==null) break; for(int pg=0;pg<n;pg+=4096){ bool nz=false; for(int i=pg;i<pg+4096&&i+8<=n;i+=8){ ulong v=BitConverter.ToUInt64(b,i); if(v==0) continue; nz=true; if(v>0x7FF000000000&&v<0x7FFFFFFF0000){ var w=En(v); if(w!=null){ int c0; cnt.TryGetValue(w,out c0); cnt[w]=c0+1; } } } if(!nz) z+=4096; } a+=(ulong)n; } }
   cero+=z;
   if(hp!=0){ heap+=tam; double[] x; if(!montones.TryGetValue(hp,out x)){ montones[hp]=x=new double[3]; hm[hp]=new Dictionary<string,int>(); } x[0]+=tam; x[1]++; x[2]+=z; foreach(var y in cnt){ int c1; hm[hp].TryGetValue(y.Key,out c1); hm[hp][y.Key]=c1+y.Value; } }
   else { otra+=tam; otras.Add(Tuple.Create(tam,z,kv.Key,kv.Value[0].Prot,Top(cnt))); } }
  double prv=p.PrivateMemorySize64;
  o.AppendLine("TOTAL priv="+MB(prv)+" ws="+MB(p.WorkingSet64)+" | montones="+MB(heap)+" otras="+MB(otra)+" pilas="+MB(pila)+" imagenEscribible="+MB(imgp)+" mapeada="+MB(map)+" paginasCero="+MB(cero)+" | hilos="+p.Threads.Count+" handles="+p.HandleCount+" GDI="+GetGuiResources(h,0)+" USER="+GetGuiResources(h,1)+" modulos="+mods.Count);
  o.AppendLine(" hilos por módulo: "+string.Join(", ",hilos.GroupBy(x=>x).OrderByDescending(g=>g.Count()).Select(g=>g.Key+"x"+g.Count())));
  if(detalle){ foreach(var m in montones.OrderByDescending(m=>m.Value[0]).Take(8)) o.AppendLine(" monton "+m.Key.ToString("X")+" "+MB(m.Value[0])+" MB seg="+m.Value[1]+" cero="+MB(m.Value[2])+" ["+Top(hm[m.Key])+"]");
   var gr=otras.GroupBy(x=>x.Item1<65536?"<64K":x.Item1<262144?"64-256K":x.Item1<1048576?"256K-1M":x.Item1<4194304?"1-4M":">=4M"); foreach(var g in gr.OrderBy(g=>g.Key)) o.AppendLine(" otras "+g.Key+": n="+g.Count()+" "+MB(g.Sum(x=>x.Item1))+" MB cero="+MB(g.Sum(x=>x.Item2)));
   foreach(var x in otras.OrderByDescending(x=>x.Item1).Take(14)) o.AppendLine("  reg "+x.Item3.ToString("X")+" "+MB(x.Item1)+" MB cero="+MB(x.Item2)+" prot=0x"+x.Item4.ToString("X")+" ["+x.Item5+"]"); }
  CloseHandle(h); return o.ToString(); }
 static string Top(Dictionary<string,int> d){ return string.Join(" ",d.OrderByDescending(x=>x.Value).Take(5).Select(x=>x.Key+":"+x.Value)); }
}
"@
