<%@ Page Title="Register" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="Register.aspx.cs" Inherits="ClassASPNET.RegisterPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="card">
    <asp:CreateUserWizard ID="ctlRegister" runat="server" LoginCreatedUser="false" ContinueDestinationPageUrl="~/Account/Login.aspx" OnCreatingUser="ctlRegister_CreatingUser" OnCreatedUser="ctlRegister_CreatedUser" OnCreateUserError="ctlRegister_CreateUserError">
        <WizardSteps>
            <asp:CreateUserWizardStep ID="stepCreate" runat="server" Title="Create an account" />
            <asp:CompleteWizardStep ID="stepComplete" runat="server" Title="Finished" />
        </WizardSteps>
    </asp:CreateUserWizard>
</div>
<p>Registered accounts: <asp:Label ID="lblAccounts" runat="server" CssClass="tag" /></p>
</asp:Content>
