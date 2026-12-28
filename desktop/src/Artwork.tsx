export function Mark() {
  return <svg aria-hidden="true" width="34" height="36" viewBox="0 0 34 36" fill="none">
    <rect x="6" width="27" height="30" rx="5" fill="#88D5BC" />
    <rect y="5" width="28" height="31" rx="5" fill="#08775F" />
    <path d="M6 13h16M6 18h7m-7 5h4" stroke="white" strokeWidth="2.3" strokeLinecap="round" />
    <path d="m14 25 3 3 6-7" stroke="#D3FFB9" strokeWidth="2.7" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
}

export function Workbook({ source }: { source: boolean }) {
  const accent = source ? '#08775f' : '#3260ae'
  const muted = source ? '#b2e4d0' : '#bdd5ff'
  const light = source ? '#dff5e9' : '#e5efff'
  return <svg className="workbook" aria-hidden="true" viewBox="0 0 172 122" fill="none">
    <rect x="41" y="18" width="93" height="88" rx="9" transform="rotate(-11 88 62)" fill={muted} />
    <rect x="48" y="18" width="96" height="88" rx="8" transform="rotate(8 96 62)" fill={light} stroke={muted} />
    <rect x="34" y="17" width="99" height="88" rx="7" fill="white" stroke={accent} strokeWidth="1.7"/>
    <path d="M34 24a7 7 0 017-7h85a7 7 0 017 7v12H34Z" fill={accent}/>
    <path d="M44 27h20" stroke="white" strokeWidth="3" strokeLinecap="round"/>
    <circle cx="117" cy="27" r="2" fill="white" />
    <circle cx="124" cy="27" r="2" fill={muted} />
    {source ? <>
      <rect x="66" y="37" width="30" height="67" fill={light}/>
      <path d="M65 37v67m32-67v67M35 53h97m-97 17h97M35 87h97" stroke={muted} strokeWidth="1.4"/>
      {[45,62,79,96].map((y,i)=><g key={y}>
        <path d={'M43 '+y+'h12m52 0h'+(i%2?10:17)} stroke="#b4c9c1" strokeWidth="3" strokeLinecap="round"/>
        <path d={'M73 '+y+'h16'} stroke={accent} strokeWidth="3" strokeLinecap="round"/>
      </g>)}
      <rect x="20" y="59" width="38" height="37" rx="7" fill={accent}/>
      <circle cx="39" cy="72" r="5.5" fill="white"/>
      <path d="M29 87c0-10 20-10 20 0" fill="white" />
    </> : <>
      <path d="M46 50h17m-17 10h24m-24 10h10" stroke="#abc2e2" strokeWidth="3.6" strokeLinecap="round"/>
      {[20,39,29].map((h,i)=><rect key={h} x={77+i*15} y={86-h} width="10" height={h} rx="2" fill={i===1?accent:muted}/>)}
      <path d="M46 91h74" stroke={muted} strokeWidth="2"/>
      <rect x="109" y="72" width="39" height="37" rx="7" fill={accent}/>
      <path d="M119 84h19m-19 7h13m-13 7h8" stroke="white" strokeWidth="3" strokeLinecap="round"/>
    </>}
  </svg>
}
