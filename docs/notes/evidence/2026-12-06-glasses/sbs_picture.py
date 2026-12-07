import tkinter as tk,sys
K=1.25; W,H=4800,1350; r=tk.Tk(); r.overrideredirect(True); r.geometry(f"{W}x{H}+0+0"); r.attributes('-topmost',True)
c=tk.Canvas(r,width=W,height=H,bg='black',highlightthickness=0); c.pack()
_r,_t=c.create_rectangle,c.create_text
c.create_rectangle=lambda a,b,cc,d,**k:_r(a*K,b*K,cc*K,d*K,**k)
c.create_text=lambda a,b,**k:_t(a*K,b*K,**{**k,'font':(k['font'][0],int(k['font'][1]*K))+tuple(k['font'][2:])})
def eye(x0,label,col,sign):
    c.create_rectangle(x0+10,10,x0+1910,1070,outline=col,width=6)
    c.create_text(x0+960,150,text=label,fill=col,font=('Sans',80,'bold'))
    for i,(name,d) in enumerate([('NEAR',-24),('SCREEN',0),('FAR',24)]):
        cx=x0+480+i*480+sign*d//2
        c.create_rectangle(cx-110,430,cx+110,650,fill='white')
        c.create_text(cx,720,text=name,fill='white',font=('Sans',36))
    c.create_text(x0+960,950,text='close one eye at a time: each eye should see only its own label',fill='gray70',font=('Sans',26))
eye(0,'LEFT EYE','#ff5555',-1); eye(1920,'RIGHT EYE','#55aaff',1)
r.after(int(sys.argv[1])*1000,r.destroy); r.bind('<Escape>',lambda e:r.destroy()); r.mainloop()
