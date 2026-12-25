import { createContext, useContext } from 'react';

// Whether the UI draws game icons ("images") or names only ("text"): the
// settings cog's choice, provided by ImagesProvider (components/EntityIcon.jsx).
export const ImagesContext = createContext({ images: false, setImages: () => {} });
export const useImages = () => useContext(ImagesContext);
