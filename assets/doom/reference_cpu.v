// rv32_core: a single-cycle RV32IM CPU.
//
// Every clock does one whole instruction: fetch it, decode it, read two registers, compute,
// touch memory, and write the result back. The memory bus is combinational for reads
// (imem_data and dmem_rdata answer in the same cycle) and stores happen at the clock edge,
// so nothing here needs a pipeline or a stall.
//
// FENCE, ECALL and EBREAK do nothing here: the program halts by storing to the halt port.
module rv32_core(
    input         clk,
    input         rst,         // active high: hold PC at 0
    input  [31:0] imem_data,   // the instruction word at imem_addr
    input  [31:0] dmem_rdata,  // the aligned word holding dmem_addr
    output [31:0] imem_addr,
    output [31:0] dmem_addr,
    output [31:0] dmem_wdata,
    output [3:0]  dmem_wmask,  // byte lanes to store: bit i writes byte i of the word
    output        dmem_we
);

    // Major opcodes (instr[6:0]).
    localparam OP_LUI    = 7'b0110111;
    localparam OP_AUIPC  = 7'b0010111;
    localparam OP_JAL    = 7'b1101111;
    localparam OP_JALR   = 7'b1100111;
    localparam OP_BRANCH = 7'b1100011;
    localparam OP_LOAD   = 7'b0000011;
    localparam OP_STORE  = 7'b0100011;
    localparam OP_IMM    = 7'b0010011;
    localparam OP_REG    = 7'b0110011;

    // ---------------------------------------------------------------- 1. Fetch
    // The PC addresses instruction memory; the word comes back in the same cycle.
    reg [31:0] pc;
    assign imem_addr = pc;
    wire [31:0] instr = imem_data;
    wire [31:0] pc_plus4 = pc + 32'd4;

    // ---------------------------------------------------------------- 2. Decode
    // Every format keeps its fields in the same bit positions, so we can slice them all
    // unconditionally and let each instruction use the ones it needs.
    wire [6:0] opcode = instr[6:0];
    wire [4:0] rd     = instr[11:7];
    wire [2:0] funct3 = instr[14:12];
    wire [4:0] rs1    = instr[19:15];
    wire [4:0] rs2    = instr[24:20];
    wire [6:0] funct7 = instr[31:25];

    wire is_branch = opcode == OP_BRANCH;
    wire is_store  = opcode == OP_STORE;
    wire is_reg_op = opcode == OP_REG;
    // RV32M shares the register-register opcode; funct7 = 1 marks multiply/divide.
    wire is_muldiv = is_reg_op & (funct7 == 7'b0000001);

    // ---------------------------------------------------------------- 3. Immediates
    // Each format scatters its immediate differently; instr[31] is always the sign bit.
    wire [31:0] imm_i = {{20{instr[31]}}, instr[31:20]};
    wire [31:0] imm_s = {{20{instr[31]}}, instr[31:25], instr[11:7]};
    wire [31:0] imm_b = {{19{instr[31]}}, instr[31], instr[7], instr[30:25], instr[11:8], 1'b0};
    wire [31:0] imm_u = {instr[31:12], 12'b0};
    wire [31:0] imm_j = {{11{instr[31]}}, instr[31], instr[19:12], instr[20], instr[30:21], 1'b0};

    // ---------------------------------------------------------------- 4. Register file
    // 32 registers, two read ports, one write port (section 9). x0 is never written, so it
    // keeps its power-on value 0.
    reg [31:0] x [0:31];
    wire [31:0] rs1_val = x[rs1];
    wire [31:0] rs2_val = x[rs2];

    // ---------------------------------------------------------------- 5. ALU
    // Register ops use rs2; immediate ops use the I-immediate (shift amounts sit in its low
    // five bits). instr[30] picks SUB over ADD (register ops only: there is no SUBI) and
    // arithmetic over logical right shift.
    wire [31:0] alu_a = rs1_val;
    wire [31:0] alu_b = is_reg_op ? rs2_val : imm_i;
    wire [4:0]  shamt = alu_b[4:0];

    reg [31:0] alu_out;
    always @(*) begin
        case (funct3)
            3'b000:  alu_out = (is_reg_op & instr[30]) ? alu_a - alu_b : alu_a + alu_b; // ADD/SUB
            3'b001:  alu_out = alu_a << shamt;                                           // SLL
            3'b010:  alu_out = {31'b0, $signed(alu_a) < $signed(alu_b)};                 // SLT
            3'b011:  alu_out = {31'b0, alu_a < alu_b};                                   // SLTU
            3'b100:  alu_out = alu_a ^ alu_b;                                            // XOR
            3'b101:  alu_out = instr[30] ? $signed(alu_a) >>> shamt : alu_a >> shamt;   // SRA/SRL
            3'b110:  alu_out = alu_a | alu_b;                                            // OR
            default: alu_out = alu_a & alu_b;                                            // AND
        endcase
    end

    // ---------------------------------------------------------------- 6. Multiply / divide
    // MULH, MULHSU and MULHU want the top half of the full 64-bit product, so widen each
    // operand to 64 bits (sign- or zero-extended as the instruction says) and multiply.
    // The low half is the same either way, so MUL reads it from the same product.
    // Divide by zero and overflow follow the RISC-V rules inside the divider cells.
    wire a_is_signed = (funct3 == 3'b001) | (funct3 == 3'b010);  // MULH, MULHSU
    wire b_is_signed = (funct3 == 3'b001);                       // MULH
    wire [63:0] a_wide  = {{32{a_is_signed & rs1_val[31]}}, rs1_val};
    wire [63:0] b_wide  = {{32{b_is_signed & rs2_val[31]}}, rs2_val};
    wire [63:0] product = a_wide * b_wide;

    reg [31:0] muldiv_out;
    always @(*) begin
        case (funct3)
            3'b000:  muldiv_out = product[31:0];                        // MUL
            3'b100:  muldiv_out = $signed(rs1_val) / $signed(rs2_val);  // DIV
            3'b101:  muldiv_out = rs1_val / rs2_val;                    // DIVU
            3'b110:  muldiv_out = $signed(rs1_val) % $signed(rs2_val);  // REM
            3'b111:  muldiv_out = rs1_val % rs2_val;                    // REMU
            default: muldiv_out = product[63:32];                       // MULH, MULHSU, MULHU
        endcase
    end

    // ---------------------------------------------------------------- 7. Branches and next PC
    reg take_branch;
    always @(*) begin
        case (funct3)
            3'b000:  take_branch = rs1_val == rs2_val;                    // BEQ
            3'b001:  take_branch = rs1_val != rs2_val;                    // BNE
            3'b100:  take_branch = $signed(rs1_val) < $signed(rs2_val);   // BLT
            3'b101:  take_branch = $signed(rs1_val) >= $signed(rs2_val);  // BGE
            3'b110:  take_branch = rs1_val < rs2_val;                     // BLTU
            3'b111:  take_branch = rs1_val >= rs2_val;                    // BGEU
            default: take_branch = 1'b0;
        endcase
    end

    reg [31:0] next_pc;
    always @(*) begin
        case (opcode)
            OP_JAL:  next_pc = pc + imm_j;
            OP_JALR: next_pc = (rs1_val + imm_i) & ~32'd1;  // the target's low bit is dropped
            default: next_pc = (is_branch & take_branch) ? pc + imm_b : pc_plus4;
        endcase
    end

    // ---------------------------------------------------------------- 8. Load/store byte lanes
    // The bus moves whole aligned words. A store puts its byte (or half) in every lane it
    // could land in, and the mask says which lane(s) memory should actually write. A load
    // gets the whole word back and shifts the wanted byte (or half) down to bit 0 itself.
    wire [31:0] mem_addr = rs1_val + (is_store ? imm_s : imm_i);
    wire [1:0]  byte_off = mem_addr[1:0];
    assign dmem_addr = mem_addr;
    assign dmem_we   = is_store;

    // funct3[1:0]: 00 = byte, 01 = half, 10 = word.
    assign dmem_wdata = funct3[1] ? rs2_val
                      : funct3[0] ? {2{rs2_val[15:0]}}
                      :             {4{rs2_val[7:0]}};
    assign dmem_wmask = funct3[1] ? 4'b1111
                      : funct3[0] ? 4'b0011 << byte_off
                      :             4'b0001 << byte_off;

    wire [31:0] load_word = dmem_rdata >> {byte_off, 3'b000};
    reg [31:0] load_val;
    always @(*) begin
        case (funct3)
            3'b000:  load_val = {{24{load_word[7]}}, load_word[7:0]};    // LB
            3'b001:  load_val = {{16{load_word[15]}}, load_word[15:0]};  // LH
            3'b100:  load_val = {24'b0, load_word[7:0]};                 // LBU
            3'b101:  load_val = {16'b0, load_word[15:0]};                // LHU
            default: load_val = dmem_rdata;                              // LW
        endcase
    end

    // ---------------------------------------------------------------- 9. Writeback
    // Pick what lands in rd. Branches, stores and FENCE/SYSTEM write nothing.
    reg [31:0] rd_val;
    reg        rd_we;
    always @(*) begin
        rd_we = 1'b1;
        case (opcode)
            OP_LUI:          rd_val = imm_u;
            OP_AUIPC:        rd_val = pc + imm_u;
            OP_JAL, OP_JALR: rd_val = pc_plus4;
            OP_LOAD:         rd_val = load_val;
            OP_IMM:          rd_val = alu_out;
            OP_REG:          rd_val = is_muldiv ? muldiv_out : alu_out;
            default: begin
                rd_val = 32'd0;
                rd_we  = 1'b0;
            end
        endcase
    end

    always @(posedge clk) begin
        if (rd_we && rd != 5'd0)
            x[rd] <= rd_val;
    end

    always @(posedge clk) begin
        if (rst)
            pc <= 32'd0;
        else
            pc <= next_pc;
    end

endmodule
