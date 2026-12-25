import { useMemo } from 'react';
import { ImagesContext, useImages } from '../hooks/useImages';
import { usePersistentState, isBool } from '../hooks/usePersistentState';
import { iconPath } from '../utils/icons';

export function ImagesProvider({ children }) {
  const [images, setImages] = usePersistentState('csim_ui_images', true, isBool);
  const value = useMemo(() => ({ images, setImages }), [images, setImages]);
  return <ImagesContext.Provider value={value}>{children}</ImagesContext.Provider>;
}

// The game's icon for an engine id, drawn beside its name (hence the empty
// alt). Nothing in text mode, or when the id has no icon.
export function EntityIcon({ hrid, size = 20 }) {
  const { images } = useImages();
  const src = images ? iconPath(hrid) : null;
  if (!src) return null;
  return <img className="entity-icon" src={src} alt="" width={size} height={size} loading="lazy" />;
}
