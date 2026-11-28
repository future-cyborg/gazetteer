"""Duplicate DataModel definition (a of 5 extras). Tests defined-in-many-places penalty."""


class DataModel:
    """Duplicate definition of DataModel."""

    def __init__(self, name, value):
        self.name = name
        self.value = value

    def serialize(self):
        return {"name": self.name, "value": self.value}
