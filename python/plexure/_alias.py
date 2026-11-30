"""``Parameter[T]``: both the annotation of nodes returning a parameter and what
makes one, ``Parameter[int]("count")``."""

import types


class ParameterAlias(types.GenericAlias):
    """Unlike other generic aliases, calling it passes ``T`` on."""

    def __call__(self, *args, **kwargs):
        if len(self.__args__) != 1:
            raise TypeError(f"{self} must have one type: Parameter[T]")
        return self.__origin__._of(self.__args__[0], *args, **kwargs)  # pyright: ignore[reportAttributeAccessIssue]
