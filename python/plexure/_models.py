"""Models of metadata: a ``dataclass`` or ``pydantic.BaseModel`` with at most
one field which is a shape, and fields of types which can be entered."""

import dataclasses
import sys
import typing

from ._shapes import _SHAPES


def _is_pydantic(cls: type) -> bool:
    pydantic = sys.modules.get("pydantic")
    return pydantic is not None and issubclass(cls, pydantic.BaseModel)


def is_model(cls: object) -> bool:
    return isinstance(cls, type) and (
        dataclasses.is_dataclass(cls) or _is_pydantic(cls)
    )


def _fields(cls: type):
    """Per field: its name, the name to pass it as, its annotation, and its
    default in a tuple, which is empty without one."""
    if _is_pydantic(cls):
        for name, field in cls.model_fields.items():
            default = ()
            if not field.is_required():
                default = (field.get_default(call_default_factory=True),)
            yield name, field.alias or name, field.annotation, default
        return
    hints = typing.get_type_hints(cls)
    for field in dataclasses.fields(cls):
        if not field.init:
            continue
        default = ()
        if field.default is not dataclasses.MISSING:
            default = (field.default,)
        elif field.default_factory is not dataclasses.MISSING:
            default = (field.default_factory(),)
        yield field.name, field.name, hints[field.name], default


def describe(cls: type):
    """The shape of a model, if it has one, as ``(name, to pass it as, its
    class)``, and the other fields, as ``(name, to pass as, annotation,
    default)``."""
    shapes, others = [], []
    for name, passed, annotation, default in _fields(cls):
        if annotation in _SHAPES:
            shapes.append((name, passed, annotation))
        else:
            others.append((name, passed, annotation, default))
    if len(shapes) > 1:
        raise TypeError(
            f"the metadata model {cls.__name__} has {len(shapes)} fields of "
            "plexure.Rectangle, Point or Polygon, and can have one"
        )
    return (shapes[0] if shapes else None), others


def shape_field(value: object):
    """The shape of an instance of a model with one field which is one, else
    ``None``."""
    if not is_model(type(value)):
        return None
    found = [
        item
        for item in (getattr(value, name, None) for name in _names(type(value)))
        if isinstance(item, _SHAPES)
    ]
    return found[0] if len(found) == 1 else None


def _names(cls: type):
    if _is_pydantic(cls):
        return list(cls.model_fields)
    return [field.name for field in dataclasses.fields(cls)]
