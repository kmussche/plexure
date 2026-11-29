"""``plexure.Image``: an image with overlays."""

from collections.abc import Iterable


class Image:
    """An image with ``overlays``, a list of shapes drawn on top of it, such as
    :class:`plexure.Rectangle`. For a batch, they are drawn on every image, or
    give a list of shapes per image.

    Make it with :meth:`from_numpy`, whose array the node's ``@image`` says how
    to see, or :meth:`from_PIL`. ``data`` is what it was made from."""

    def __init__(self, data: object, overlays: Iterable = ()) -> None:
        if not hasattr(data, "__array__") and not _is_pil(data):
            raise TypeError(f"{type(data).__name__} is not an array or a PIL image")
        self.data = data
        self.overlays = list(overlays)

    @classmethod
    def from_numpy(cls, array: object, overlays: Iterable = ()) -> "Image":
        """An image of anything ``numpy.asarray`` takes."""
        if _is_pil(array) or not hasattr(array, "__array__"):
            raise TypeError(f"{type(array).__name__} is not an array")
        return cls(array, overlays)

    @classmethod
    def from_PIL(cls, image: object, overlays: Iterable = ()) -> "Image":
        """An image of a ``PIL.Image.Image``."""
        if not _is_pil(image):
            raise TypeError(f"{type(image).__name__} is not a PIL image")
        return cls(image, overlays)

    def __array__(self, dtype=None, copy=None):
        import numpy

        if copy:
            return numpy.array(self.data, dtype=dtype, copy=True)
        return numpy.asarray(self.data, dtype=dtype)

    def __repr__(self) -> str:
        count = len(self.overlays)
        return f"plexure.Image({type(self.data).__name__}, {count} overlays)"


def _is_pil(value: object) -> bool:
    import sys

    pil = sys.modules.get("PIL.Image")
    return pil is not None and isinstance(value, pil.Image)
