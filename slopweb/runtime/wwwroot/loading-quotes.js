// Keep the native authored-tip marker and reference appearance preference.
export function loadingHints(source, grandma, random=Math.random) {
  const tips=[...new Set(source.replace(/^\uFEFF/,'').split(/\r\n|\r|\n/)
    .filter(line=>line.trim() && !line.startsWith('#') && !(grandma && line.endsWith(' (')))
    .map(line=>line.endsWith(' (') ? line.slice(0,-2) : line))];
  let previous=-1;
  return ()=>{
    if(!tips.length)return '';
    const count=tips.length-(previous>=0 && tips.length>1 ? 1 : 0);
    let index=Math.floor(random()*count);
    if(index>=previous && previous>=0 && tips.length>1)index++;
    previous=index;
    return tips[index];
  };
}
