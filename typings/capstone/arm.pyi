ARM_OP_MEM: int
ARM_REG_PC: int

class ArmOpMem:
    base: int

class ArmOp:
    type: int
    @property
    def imm(self) -> int: ...
    @property
    def mem(self) -> ArmOpMem: ...
